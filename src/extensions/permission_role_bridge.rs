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
                let wait_owner = data.and_then(|d| {
                    d.get("wait_owner")
                        .or_else(|| d.get("waitOwner"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                });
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
}
