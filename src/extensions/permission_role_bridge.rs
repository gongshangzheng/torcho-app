//! Host-only bridge for Core-managed permission-role switches.
//!
//! Only the Torcho host process calls `authority.role_switch_managed` over its
//! authenticated Core IPC connection. Mods pass strictly `{ target, role_name }`
//! with no credentials, actor, scope, or grant identifiers.

use serde_json::{Map, Value, json};
use std::time::Duration;

pub const ROLE_SWITCH_METHOD: &str = "authority.role_switch_managed";
pub const ROLE_SWITCH_TIMEOUT: Duration = Duration::from_secs(15);

pub fn validate_switch_params(params: &Value) -> Result<Value, String> {
    let Some(map) = params.as_object() else {
        return Err("switchPermissionRole params must be an object".to_owned());
    };
    for key in map.keys() {
        if !matches!(key.as_str(), "target" | "role_name") {
            return Err(format!("switchPermissionRole rejects unexpected field {key:?}"));
        }
    }
    let Some(target) = map.get("target").and_then(Value::as_object) else {
        return Err("switchPermissionRole requires a target object".to_owned());
    };
    if target.len() != 1 {
        return Err("switchPermissionRole target must contain exactly one of terminal or agent".to_owned());
    }
    let sanitized_target = if let Some(terminal) = target.get("terminal") {
        let Some(value) = terminal.as_str().filter(|s| !s.trim().is_empty()) else {
            return Err("switchPermissionRole target.terminal must be a non-blank string".to_owned());
        };
        json!({ "terminal": value })
    } else if let Some(agent) = target.get("agent") {
        let Some(value) = agent.as_str().filter(|s| !s.trim().is_empty()) else {
            return Err("switchPermissionRole target.agent must be a non-blank string".to_owned());
        };
        json!({ "agent": value })
    } else {
        return Err("switchPermissionRole target must contain terminal or agent".to_owned());
    };
    let Some(role_name) = map.get("role_name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
        return Err("switchPermissionRole role_name must be a non-blank string".to_owned());
    };
    Ok(json!({
        "target": sanitized_target,
        "role_name": role_name,
    }))
}

pub fn normalize_core_result(result: Result<Value, &anyhow::Error>) -> Value {
    match result {
        Ok(Value::Object(mut map)) => {
            let has_envelope = map.contains_key("ok")
                || map.contains_key("error")
                || map.get("kind").and_then(Value::as_str) == Some("needs_authority");
            if !has_envelope {
                map.insert("ok".to_owned(), Value::Bool(true));
            }
            Value::Object(map)
        }
        Ok(_) => error_envelope(
            "unconfirmed_output",
            None,
            "core returned non-object role switch result",
            "",
            None,
        ),
        Err(error) => {
            if let Some(rpc) = error.downcast_ref::<crate::hc::RpcError>() {
                let data = rpc.0.get("data").and_then(Value::as_object);
                let kind = rpc.kind().unwrap_or("unknown");
                let code = rpc.0.get("code").and_then(Value::as_i64);
                let message = rpc
                    .0
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("role switch failed");
                let hint = data
                    .and_then(|d| d.get("hint"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let wait_owner = data
                    .and_then(|d| d.get("wait_owner").or_else(|| d.get("waitOwner")))
                    .or_else(|| rpc.0.get("wait_owner").or_else(|| rpc.0.get("waitOwner")))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty());
                return error_envelope(kind, code, message, hint, wait_owner);
            }
            if crate::hc::is_timeout(error) || crate::hc::no_reply(error) {
                return error_envelope("bridge_timeout", None, &error.to_string(), "", None);
            }
            error_envelope("bridge_unavailable", None, &error.to_string(), "", None)
        }
    }
}

pub fn switch_permission_role(core: &crate::hc::Core, params: Value) -> Value {
    let sanitized = match validate_switch_params(&params) {
        Ok(value) => value,
        Err(message) => return error_envelope("invalid_request", None, &message, "", None),
    };
    let result = core.call_timeout(ROLE_SWITCH_METHOD, sanitized, ROLE_SWITCH_TIMEOUT);
    match result {
        Ok(value) => normalize_core_result(Ok(value)),
        Err(error) => normalize_core_result(Err(&error)),
    }
}

fn error_envelope(
    kind: &str,
    code: Option<i64>,
    message: &str,
    hint: &str,
    wait_owner: Option<&str>,
) -> Value {
    let mut error = Map::new();
    error.insert("kind".to_owned(), Value::String(kind.to_owned()));
    if let Some(code) = code {
        error.insert("code".to_owned(), Value::Number(code.into()));
    }
    error.insert("message".to_owned(), Value::String(message.to_owned()));
    error.insert("hint".to_owned(), Value::String(hint.to_owned()));
    if let Some(wait_owner) = wait_owner {
        error.insert("wait_owner".to_owned(), Value::String(wait_owner.to_owned()));
    }
    json!({
        "ok": false,
        "error": Value::Object(error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct IsolatedCore {
        bin: std::path::PathBuf,
        root: std::path::PathBuf,
        session: String,
    }

    #[cfg(unix)]
    impl IsolatedCore {
        fn start() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};

            let bin = std::env::var_os("HC_TEST_CORE")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
                .or_else(|| crate::core_bin::find(None).ok().flatten())
                .expect("set HC_TEST_CORE=$HOME/.local/bin/hc or install herdr-core");
            assert!(crate::core_bin::version(&bin).is_some(), "{} is not herdr-core", bin.display());
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let root = std::path::PathBuf::from(format!("/tmp/hcrc-{pid}-{seq}"));
            let _ = std::fs::remove_dir_all(&root);
            for dir in ["home", "config", "state", "run"] {
                std::fs::create_dir_all(root.join(dir)).unwrap();
            }
            let core = Self { bin, root, session: format!("f{pid}{seq}") };
            let started = core.command(&["server", "start"]).output().unwrap();
            assert!(
                started.status.success(),
                "isolated core failed: {}{}",
                String::from_utf8_lossy(&started.stdout),
                String::from_utf8_lossy(&started.stderr)
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !core.socket().exists() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "isolated core never created {}",
                    core.socket().display()
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            core
        }

        fn command(&self, args: &[&str]) -> std::process::Command {
            use std::process::Stdio;

            let mut command = crate::spawn::command(&self.bin);
            command
                .args(args)
                .env_remove("HC_SOCKET")
                .env("HOME", self.root.join("home"))
                .env("XDG_CONFIG_HOME", self.root.join("config"))
                .env("XDG_STATE_HOME", self.root.join("state"))
                .env("XDG_RUNTIME_DIR", self.root.join("run"))
                .env("HC_SESSION", &self.session)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            command
        }

        fn socket(&self) -> std::path::PathBuf {
            self.root.join("run/herdr-core").join(format!("{}.sock", self.session))
        }

        fn client(&self) -> std::process::Child {
            use std::process::Stdio;

            self.command(&["connect"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("start an ordinary hc connect subprocess")
        }
    }

    #[cfg(unix)]
    impl Drop for IsolatedCore {
        fn drop(&mut self) {
            use std::process::Stdio;

            let _ = self
                .command(&["server", "stop"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(unix)]
    fn call_core(
        input: &mut impl std::io::Write,
        output: &mut impl std::io::BufRead,
        id: u64,
        method: &str,
        params: Value,
    ) -> Value {
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        input.write_all(&0u32.to_le_bytes()).unwrap();
        input.write_all(&[crate::hc::DATA]).unwrap();
        input.write_all(&(request.len() as u32).to_le_bytes()).unwrap();
        input.write_all(request.as_bytes()).unwrap();
        let mut header = [0u8; 9];
        output.read_exact(&mut header).unwrap();
        assert_eq!(u32::from_le_bytes(header[0..4].try_into().unwrap()), 0);
        assert_eq!(header[4], crate::hc::DATA);
        let mut body = vec![0; u32::from_le_bytes(header[5..9].try_into().unwrap()) as usize];
        output.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires HC_TEST_CORE implementing host-only authority.role_switch_managed (not 0.1.23)"]
    fn real_core_subprocess_role_switch_is_denied() {
        use std::io::{BufRead, BufReader, Write};

        let core = IsolatedCore::start();
        let mut child = core.client();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        input
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"hello\",\"params\":{\"framed\":true}}\n")
            .unwrap();
        let mut hello_line = String::new();
        output.read_line(&mut hello_line).unwrap();
        let hello: Value = serde_json::from_str(&hello_line).unwrap();
        assert_eq!(hello["result"]["framed"], json!(true), "core hello: {hello}");

        let spawned = call_core(
            &mut input,
            &mut output,
            1,
            "terminal.run",
            json!({
                "argv": ["/bin/sh", "-c", "sleep 60"],
                "labels": { "torcho.permission_role": "Executor" },
                "keep": true,
            }),
        );
        let target = spawned["result"]["address"]
            .as_str()
            .filter(|addr| !addr.trim().is_empty())
            .unwrap_or_else(|| panic!("terminal.run returned no address: {spawned}"))
            .to_owned();

        let listed = call_core(&mut input, &mut output, 2, "terminal.list", json!({"all": true}));
        let before_target = listed["result"]["terminals"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["address"].as_str() == Some(target.as_str())))
            .unwrap_or_else(|| panic!("ordinary subprocess socket did not list target {target}: {listed}"));
        assert_eq!(before_target["labels"]["torcho.permission_role"], json!("Executor"));

        let read_before = core.command(&["read", target.as_str()]).output().unwrap();
        assert!(
            read_before.status.success(),
            "hc read before failed: {}{}",
            String::from_utf8_lossy(&read_before.stdout),
            String::from_utf8_lossy(&read_before.stderr)
        );
        let before_output = String::from_utf8_lossy(&read_before.stdout).into_owned();

        let refused = call_core(
            &mut input,
            &mut output,
            3,
            ROLE_SWITCH_METHOD,
            json!({"target": {"terminal": target.as_str()}, "role_name": "Verifier"}),
        );
        let error = refused.get("error").unwrap_or_else(|| panic!("ordinary subprocess switched a role: {refused}"));
        let kind = error["data"]["kind"].as_str().unwrap_or_default();
        assert!(
            matches!(
                kind,
                "role_denied" | "permission_denied" | "host_identity_denied" | "host_identity_unconfigured"
            ),
            "expected an authority denial (not unknown_method), got {refused}"
        );

        let after_list = call_core(&mut input, &mut output, 4, "terminal.list", json!({"all": true}));
        let after_target = after_list["result"]["terminals"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["address"].as_str() == Some(target.as_str())))
            .unwrap_or_else(|| panic!("target {target} disappeared after denied switch: {after_list}"));
        assert_eq!(
            after_target["labels"]["torcho.permission_role"],
            json!("Executor"),
            "denied subprocess call mutated permission role label: {after_target}"
        );

        let read_after = core.command(&["read", target.as_str()]).output().unwrap();
        assert!(
            read_after.status.success(),
            "hc read after failed: {}{}",
            String::from_utf8_lossy(&read_after.stdout),
            String::from_utf8_lossy(&read_after.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&read_after.stdout).as_ref(),
            before_output.as_str(),
            "denied subprocess call delivered output to target terminal {target}"
        );

        let _ = call_core(&mut input, &mut output, 5, "terminal.kill", json!({"terminal": target.as_str()}));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn validates_exact_terminal_or_agent_target_and_rejects_extra_fields() {
        assert_eq!(
            validate_switch_params(&json!({ "target": { "terminal": "t7" }, "role_name": "DocReviewer" })),
            Ok(json!({ "target": { "terminal": "t7" }, "role_name": "DocReviewer" }))
        );
        assert_eq!(
            validate_switch_params(&json!({ "target": { "agent": "run-9" }, "role_name": "Verifier" })),
            Ok(json!({ "target": { "agent": "run-9" }, "role_name": "Verifier" }))
        );
        for bad in [
            json!(null),
            json!({ "target": { "terminal": "t7", "agent": "run-9" }, "role_name": "Verifier" }),
            json!({ "target": {}, "role_name": "Verifier" }),
            json!({ "target": { "terminal": "   " }, "role_name": "Verifier" }),
            json!({ "target": { "agent": 42 }, "role_name": "Verifier" }),
            json!({ "target": "t7", "role_name": "Verifier" }),
            json!({ "target": { "terminal": "t7" }, "role_name": 123 }),
            json!({ "target": { "terminal": "t7" }, "role_name": "  " }),
            json!({ "target": { "terminal": "t7" }, "role_name": "Verifier", "coordinator.token": "secret" }),
            json!({ "target": { "terminal": "t7" }, "role_name": "Verifier", "actor": "agent" }),
            json!({ "target": { "terminal": "t7" }, "role_name": "Verifier", "parent_grant_id": "g1" }),
            json!({ "target": { "terminal": "t7" }, "role_name": "Verifier", "scope": "all" }),
            json!({ "target": { "terminal": "t7" }, "role_name": "Verifier", "method": "authority.role_switch_managed" }),
        ] {
            assert!(validate_switch_params(&bad).is_err(), "expected rejection for {bad}");
        }
    }

    #[test]
    fn normalizes_core_success_delivery_warning_and_rpc_error_envelopes() {
        let delivered = normalize_core_result(Ok(json!({
            "role_name": "DocReviewer",
            "notification_delivered": true,
            "labels": { "torcho.permission_role": "DocReviewer" },
            "message": "switched"
        })));
        assert_eq!(delivered["ok"], json!(true));
        assert_eq!(delivered["notification_delivered"], json!(true));

        let undelivered = normalize_core_result(Ok(json!({
            "ok": true,
            "role_name": "DocReviewer",
            "notification_delivered": false,
            "notification_error": "no live terminal",
            "labels": { "torcho.permission_role": "DocReviewer" }
        })));
        assert_eq!(undelivered["notification_delivered"], json!(false));
        assert_eq!(undelivered["notification_error"], json!("no live terminal"));

        let paused = normalize_core_result(Ok(json!({
            "kind": "needs_authority",
            "message": "approval required",
            "waitOwner": "planner"
        })));
        assert_eq!(paused["kind"], json!("needs_authority"));
        assert!(paused.get("ok").is_none());

        let non_object = normalize_core_result(Ok(json!("unexpected")));
        assert_eq!(non_object["ok"], json!(false));
        assert_eq!(non_object["error"]["kind"], json!("unconfirmed_output"));

        let rpc_err = anyhow::Error::new(crate::hc::RpcError(json!({
            "code": -32001,
            "message": "approval needed",
            "data": { "kind": "needs_authority", "hint": "approve in UI", "wait_owner": "owner" }
        })));
        let normalized_rpc = normalize_core_result(Err(&rpc_err));
        assert_eq!(normalized_rpc["ok"], json!(false));
        assert_eq!(normalized_rpc["error"]["kind"], json!("needs_authority"));
        assert_eq!(normalized_rpc["error"]["code"], json!(-32001));
        assert_eq!(normalized_rpc["error"]["hint"], json!("approve in UI"));
        assert_eq!(normalized_rpc["error"]["wait_owner"], json!("owner"));

        let denied = anyhow::Error::new(crate::hc::RpcError(json!({
            "code": -32002,
            "message": "two grants match",
            "data": { "kind": "ambiguous_target_grant" }
        })));
        assert_eq!(
            normalize_core_result(Err(&denied))["error"]["kind"],
            json!("ambiguous_target_grant")
        );

        let generic = anyhow::anyhow!("socket disconnected");
        assert_eq!(
            normalize_core_result(Err(&generic))["error"]["kind"],
            json!("bridge_unavailable")
        );
    }

    #[test]
    fn normalizes_top_level_wait_owner_and_timeout_errors() {
        let top_level_wait = anyhow::Error::new(crate::hc::RpcError(json!({
            "code": -32001,
            "message": "approval needed",
            "waitOwner": "planner",
            "data": { "kind": "needs_authority" }
        })));
        let normalized = normalize_core_result(Err(&top_level_wait));
        assert_eq!(normalized["ok"], json!(false));
        assert_eq!(normalized["error"]["kind"], json!("needs_authority"));
        assert_eq!(normalized["error"]["wait_owner"], json!("planner"));

        let timed_out = anyhow::Error::new(crate::hc::ReplyTimeout);
        assert_eq!(normalize_core_result(Err(&timed_out))["error"]["kind"], json!("bridge_timeout"));

        let disconnected = anyhow::Error::new(crate::hc::ReplyDisconnected);
        assert_eq!(normalize_core_result(Err(&disconnected))["error"]["kind"], json!("bridge_timeout"));
    }
}
