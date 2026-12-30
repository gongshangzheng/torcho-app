const FINITE_MS = value => typeof value === "number" && Number.isFinite(value);

export function isRemoteAddress(address) {
  return typeof address === "string" && address.includes("/");
}

export function bindKillTarget(terminal, label = "") {
  const address = typeof terminal?.address === "string" ? terminal.address.trim() : "";
  const canonical = address || null;
  return {
    address: canonical,
    label: typeof label === "string" ? label.trim() : "",
    isRemote: canonical ? isRemoteAddress(canonical) : false,
    isLive: terminal?.state === "live",
    createdMs: FINITE_MS(terminal?.created_ms) ? terminal.created_ms : null,
    programStartedMs: FINITE_MS(terminal?.program_started_ms) ? terminal.program_started_ms : null,
  };
}

export function killEligibility(target) {
  if (!target?.address) {
    return { eligible: false, reason: "Missing terminal ID." };
  }
  if (!target.isLive) {
    return { eligible: false, reason: "Terminal is not live." };
  }
  if (target.isRemote) {
    return { eligible: false, reason: "Kill is unavailable for remote terminals." };
  }
  if (target.createdMs === null || target.programStartedMs === null) {
    return { eligible: false, reason: "Terminal identity facts are unavailable." };
  }
  return { eligible: true, reason: null };
}

function killParamsFromSchema(parsed) {
  if (!parsed || typeof parsed !== "object") return null;
  const methods = parsed.methods;
  if (Array.isArray(methods)) {
    const entry = methods.find(item => item?.name === "terminal.kill" || item?.method === "terminal.kill");
    return entry?.params ?? entry?.parameters ?? null;
  }
  if (methods && typeof methods === "object") {
    const entry = methods["terminal.kill"];
    if (entry && typeof entry === "object") return entry.params ?? entry.parameters ?? entry;
  }
  const direct = parsed["terminal.kill"];
  if (direct && typeof direct === "object") return direct.params ?? direct.parameters ?? direct;
  return null;
}

export function hasGuardedKillSchema(parsed) {
  const params = killParamsFromSchema(parsed);
  if (!params) return false;
  if (Array.isArray(params)) {
    return params.some(param => param === "force" || param?.name === "force");
  }
  if (typeof params !== "object") return false;
  if (params.properties && typeof params.properties === "object") {
    return Object.prototype.hasOwnProperty.call(params.properties, "force");
  }
  if (typeof params.$ref === "string") {
    const name = params.$ref.split("/").pop();
    const def = parsed?.schemas?.[name] ?? parsed?.components?.schemas?.[name] ?? parsed?.definitions?.[name];
    if (def?.properties && typeof def.properties === "object") {
      return Object.prototype.hasOwnProperty.call(def.properties, "force");
    }
  }
  return Object.prototype.hasOwnProperty.call(params, "force");
}

export function sameLiveInstance(expected, actual) {
  if (!expected?.address || expected.createdMs === null || expected.programStartedMs === null) return false;
  if (!actual || typeof actual !== "object") return false;
  return actual.address === expected.address
    && actual.state === "live"
    && FINITE_MS(actual.created_ms)
    && actual.created_ms === expected.createdMs
    && FINITE_MS(actual.program_started_ms)
    && actual.program_started_ms === expected.programStartedMs;
}

function parseJson(text) {
  if (typeof text !== "string" || !text.trim()) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function stripForceHint(text) {
  if (typeof text !== "string") return "";
  return text
    .split(/\s*(?:;|,|\.)\s*/)
    .filter(part => !/--force\b|\bforce\s*[:=]\s*true\b/i.test(part))
    .join(". ")
    .trim();
}

export function classifyKillResult(result, target) {
  const address = target?.address ?? "";
  if (!result || typeof result.code !== "number") {
    return {
      state: "unconfirmed",
      title: "Kill result unconfirmed",
      body: `No readable reply arrived for ${address}. No retry was sent.`,
      level: "warning",
    };
  }
  const stdoutJson = parseJson(result.stdout);
  const stderrJson = parseJson(result.stderr);
  if (result.code !== 0) {
    const payload = stderrJson ?? stdoutJson;
    const error = payload?.error && typeof payload.error === "object" ? payload.error : payload;
    const kind = typeof error?.kind === "string" ? error.kind : typeof error?.code === "string" ? error.code : "error";
    if (kind === "run_bound") {
      const runId = error?.run_id ?? error?.runId ?? error?.details?.run_id ?? null;
      const attempt = error?.attempt ?? error?.details?.attempt ?? null;
      const cancelHint = runId && attempt !== null && attempt !== undefined
        ? `Cancel it with: torcho run cancel ${runId} --attempt ${attempt}.`
        : runId
          ? `Cancel it with: torcho run cancel ${runId}.`
          : "Cancel it with: torcho run cancel <run-id> --attempt <attempt>.";
      const label = runId && attempt !== null && attempt !== undefined
        ? `active run ${runId} (attempt ${attempt})`
        : runId
          ? `active run ${runId}`
          : "an active run";
      return {
        state: "refused",
        kind: "run_bound",
        runId,
        attempt,
        title: "Kill refused: active run",
        body: `${address} is bound to ${label}. ${cancelHint} No force or retry request was sent.`,
        level: "warning",
      };
    }
    const rawMessage = typeof error?.message === "string" ? error.message
      : (result.stderr?.trim() || result.stdout?.trim() || "Core refused the kill request.");
    const hint = stripForceHint(error?.hint);
    return {
      state: "refused",
      kind,
      title: "Kill refused",
      body: [stripForceHint(rawMessage) || rawMessage, hint].filter(Boolean).join(" "),
      level: "error",
    };
  }
  if (!stdoutJson || typeof stdoutJson !== "object") {
    return {
      state: "unconfirmed",
      title: "Kill result unconfirmed",
      body: `Received an unreadable response for ${address}. No retry was sent.`,
      level: "warning",
    };
  }
  const terminal = stdoutJson.terminal && typeof stdoutJson.terminal === "object" ? stdoutJson.terminal : stdoutJson;
  if (terminal.address && terminal.address !== address) {
    return {
      state: "unconfirmed",
      title: "Kill result unconfirmed",
      body: `Response terminal ${terminal.address} did not match ${address}. No retry was sent.`,
      level: "warning",
    };
  }
  if (terminal.state === "finished") {
    return {
      state: "stopped",
      title: "Terminal stopped",
      body: `${address} stopped.`,
      level: "info",
      terminal,
    };
  }
  if (terminal.state === "live") {
    return {
      state: "unconfirmed",
      title: "Kill result unconfirmed",
      body: `${address} was still live when the request returned. No retry was sent.`,
      level: "warning",
      terminal,
    };
  }
  return {
    state: "unconfirmed",
    title: "Kill result unconfirmed",
    body: `Could not confirm whether ${address} stopped. No retry was sent.`,
    level: "warning",
  };
}

export async function checkGuardedKillSchema(runHc) {
  let schemaReply;
  try {
    schemaReply = await runHc(["--json", "schema"]);
  } catch (error) {
    return {
      ok: false,
      reason: `Could not check Core guard support: ${String(error?.message ?? error)}.`,
    };
  }
  const schema = schemaReply?.code === 0 ? parseJson(schemaReply.stdout) : null;
  if (!hasGuardedKillSchema(schema)) {
    return {
      ok: false,
      reason: "Connected Core does not advertise the guarded kill contract (terminal.kill force parameter).",
    };
  }
  return { ok: true, reason: null };
}

export async function verifyAndKillTarget({ target, runHc, getTerminals }) {
  const eligibility = killEligibility(target);
  if (!eligibility.eligible) {
    return { state: "failed_verify", title: "Kill not sent", body: eligibility.reason, level: "warning" };
  }
  const guard = await checkGuardedKillSchema(runHc);
  if (!guard.ok) {
    return {
      state: "failed_verify",
      title: "Kill not sent",
      body: guard.reason,
      level: "warning",
    };
  }
  let getReply;
  try {
    getReply = await runHc(["--json", "get", target.address]);
  } catch (error) {
    return {
      state: "failed_verify",
      title: "Kill not sent",
      body: `Could not confirm live terminal ${target.address}: ${String(error?.message ?? error)}.`,
      level: "warning",
    };
  }
  const getJson = getReply?.code === 0 ? parseJson(getReply.stdout) : null;
  const cliTerminal = getJson?.terminal && typeof getJson.terminal === "object" ? getJson.terminal : getJson;
  if (!sameLiveInstance(target, cliTerminal)) {
    return {
      state: "failed_verify",
      title: "Kill not sent",
      body: `${target.address} is no longer the same live terminal instance.`,
      level: "warning",
    };
  }
  const appTerminal = getTerminals().find(item => item.address === target.address);
  if (!sameLiveInstance(target, appTerminal)) {
    return {
      state: "failed_verify",
      title: "Kill not sent",
      body: `${target.address} changed or left the sidebar before dispatch.`,
      level: "warning",
    };
  }
  try {
    const killReply = await runHc(["--json", "kill", target.address]);
    return classifyKillResult(killReply, target);
  } catch (error) {
    return {
      state: "unconfirmed",
      title: "Kill result unconfirmed",
      body: `Lost contact while stopping ${target.address}: ${String(error?.message ?? error)}. No retry was sent.`,
      level: "warning",
    };
  }
}
