// Permission-role badges and role switching backed by core's role catalog and
// the Torcho host's native bridge. Switching only runs through the host bridge,
// never a CLI or credential token. Core owns grants, credentials, and
// target-agent notifications; this module never edits labels or messages agents.

export const PERMISSION_ROLE_LABEL = "torcho.permission_role";
export const UNSET_ROLE_TEXT = "未设置";

export function permissionRoleBadge(labels) {
  const value = labels?.[PERMISSION_ROLE_LABEL];
  const roleName = typeof value === "string" && value.trim() ? value : null;
  return { roleName, isSet: roleName !== null, text: roleName ?? UNSET_ROLE_TEXT };
}

function parseJson(text) {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function failureFromOutput(result) {
  const errorBody = [result.stderr, result.stdout]
    .map(text => parseJson((text ?? "").trim()))
    .map(parsed => parsed?.error)
    .find(error => error && typeof error === "object");
  const raw = (result.stderr || result.stdout || "").trim();
  const kind = typeof errorBody?.kind === "string" && errorBody.kind
    ? errorBody.kind
    : result.code === 2 ? "usage_error" : "command_failed";
  const message = typeof errorBody?.message === "string" && errorBody.message
    ? errorBody.message
    : (raw.split("\n")[0] || `torcho exited with code ${result.code}`);
  const hint = typeof errorBody?.hint === "string" ? errorBody.hint : "";
  const error = { kind, code: result.code, message, hint };
  return error;
}

function failureNotice(error) {
  const suffix = error.hint ? `\n${error.hint}` : "";
  if (error.kind === "permission_denied" || error.kind === "role_denied") {
    return { title: "Role switch not permitted", body: `${error.message}${suffix}`, level: "error" };
  }
  if (error.kind === "ambiguous_target_grant") {
    return { title: "Role switch refused: ambiguous grants", body: `${error.message}${suffix}`, level: "error" };
  }
  return { title: "Role operation failed", body: `${error.message}${suffix}`, level: "error" };
}

function pendingNotice(error, waitOwner) {
  const suffix = error.hint ? `\n${error.hint}` : "";
  const waiting = waitOwner
    ? `Waiting for ${waitOwner} to approve.`
    : "Waiting for authority approval.";
  return { title: "Role switch needs approval", body: `${error.message}${suffix}\n${waiting}`, level: "warning" };
}

function spawnFailure(error) {
  const detail = error instanceof Error ? error.message : String(error);
  return { kind: "unavailable", code: null, message: detail, hint: "" };
}

function bridgeFailure(error) {
  const detail = error instanceof Error ? error.message : String(error);
  return { kind: "bridge_unavailable", code: null, message: detail, hint: "" };
}

export async function loadPermissionRoles({ run, checkout = null, on = null, timeoutMs = 15000 }) {
  const args = ["role", "catalog", "--json"];
  if (typeof checkout === "string" && checkout.trim()) args.push("--checkout", checkout);
  let result;
  try {
    result = await run("torcho", args, { on, timeout: timeoutMs });
  } catch (error) {
    const errorBody = spawnFailure(error);
    return { ok: false, error: errorBody, notice: { title: "torcho is unavailable", body: errorBody.message, level: "error" } };
  }
  if (result.code !== 0) {
    const error = failureFromOutput(result);
    return { ok: false, error, notice: failureNotice(error) };
  }
  const parsed = parseJson(result.stdout);
  if (!parsed || !Array.isArray(parsed.roles)
    || parsed.roles.length === 0
    || !parsed.roles.every(role => role && typeof role.name === "string" && role.name.trim())
    || new Set(parsed.roles.map(role => role.name.trim())).size !== parsed.roles.length) {
    const message = "torcho role catalog returned malformed role entries";
    const error = { kind: "invalid_output", code: result.code, message, hint: "" };
    return { ok: false, error, notice: failureNotice(error) };
  }
  return { ok: true, checkout: typeof parsed.checkout === "string" ? parsed.checkout : null, roles: parsed.roles };
}

export function roleSwitchRequest({ terminal = null, agent = null, roleName }) {
  const hasTerminal = typeof terminal === "string" && Boolean(terminal.trim());
  const hasAgent = typeof agent === "string" && Boolean(agent.trim());
  if (hasTerminal === hasAgent) throw new TypeError("provide exactly one of terminal or agent");
  if (typeof roleName !== "string" || !roleName.trim()) throw new TypeError("roleName must be non-blank");
  return { target: hasTerminal ? { terminal } : { agent }, role_name: roleName };
}

function isPlainObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function classifyRoleSwitchResponse(response) {
  if (!isPlainObject(response)) {
    const error = { kind: "unconfirmed_output", code: null, message: "host bridge returned no verifiable role switch result", hint: "" };
    return { status: "failed", error, notice: failureNotice(error) };
  }
  const errorSource = isPlainObject(response.error) ? response.error : null;
  if (response.ok === false || (response.ok !== true && errorSource)
    || (response.ok !== true && response.kind === "needs_authority")) {
    const source = errorSource ?? response;
    const error = {
      kind: typeof source.kind === "string" && source.kind ? source.kind : "unknown",
      code: typeof source.code === "number" ? source.code : null,
      message: typeof source.message === "string" && source.message ? source.message : "role switch failed",
      hint: typeof source.hint === "string" ? source.hint : "",
    };
    if (error.kind === "needs_authority") {
      const waitOwner = [source.wait_owner, source.waitOwner, response.wait_owner, response.waitOwner]
        .find(value => typeof value === "string" && value.trim()) ?? null;
      return { status: "pending_authority", error, waitOwner, notice: pendingNotice(error, waitOwner) };
    }
    return { status: "failed", error, notice: failureNotice(error) };
  }
  const valid = typeof response.role_name === "string" && Boolean(response.role_name.trim())
    && typeof response.notification_delivered === "boolean"
    && isPlainObject(response.labels);
  if (!valid) {
    const error = { kind: "unconfirmed_output", code: null, message: "host bridge returned no verifiable role switch result", hint: "" };
    return { status: "failed", error, notice: failureNotice(error) };
  }
  const roleName = response.role_name;
  const shared = {
    roleName,
    workRole: typeof response.work_role === "string" ? response.work_role : null,
    labels: response.labels,
    message: typeof response.message === "string" ? response.message : "",
  };
  if (response.notification_delivered) {
    return {
      ...shared,
      status: "switched",
      delivered: true,
      deliveryError: null,
      notice: { title: `Role switched to ${roleName}`, body: shared.message, level: "success" },
    };
  }
  const deliveryError = typeof response.notification_error === "string" && response.notification_error
    ? response.notification_error
    : shared.message || "unknown delivery error";
  return {
    ...shared,
    status: "switched_delivery_failed",
    delivered: false,
    deliveryError,
    notice: { title: "Role switched, notification not delivered", body: `${roleName}: ${deliveryError}`, level: "warning" },
  };
}

export async function switchPermissionRole({ bridge, target, roleName, notifyUser = null }) {
  const request = roleSwitchRequest({ ...target, roleName });
  let response;
  try {
    response = await bridge(request);
  } catch (error) {
    const failure = bridgeFailure(error);
    const outcome = { status: "failed", error: failure, notice: failureNotice(failure) };
    if (notifyUser) notifyUser(outcome.notice);
    return outcome;
  }
  const outcome = classifyRoleSwitchResponse(response);
  if (notifyUser) notifyUser(outcome.notice);
  return outcome;
}

// App-side presentation FSM matching fsms/permission-switch-outcome.mmd.
// Core remains the source of truth for permissions, Waiting state, and labels.
export function createPermissionSwitchController({ initialLabels = {} } = {}) {
  let state = "idle";
  let badge = permissionRoleBadge(initialLabels);
  let notice = null;
  let waitOwner = null;
  let deliveryError = null;
  let lastError = null;
  let disposed = false;
  let activeRequestId = 0;

  const snapshot = () => ({
    state,
    badge: { ...badge },
    notice,
    waitOwner,
    deliveryError,
    error: lastError,
  });

  const emit = (notifyUser, nextNotice) => {
    notice = nextNotice;
    if (notifyUser && nextNotice) notifyUser(nextNotice);
  };

  return {
    snapshot,
    applyCoreLabels(labels) {
      if (state === "disposed") return { accepted: false, ...snapshot() };
      badge = permissionRoleBadge(labels);
      return { accepted: true, ...snapshot() };
    },
    async requestSwitch({ bridge, target, roleName, notifyUser = null }) {
      if (state !== "idle") return { accepted: false, ...snapshot() };
      const request = roleSwitchRequest({ ...target, roleName });
      const requestId = ++activeRequestId;
      state = "in_flight";
      notice = null;
      waitOwner = null;
      deliveryError = null;
      lastError = null;

      let response;
      try {
        response = await bridge(request);
      } catch (error) {
        if (disposed || requestId !== activeRequestId || state !== "in_flight") {
          return { accepted: false, disposed: true, ...snapshot() };
        }
        const failure = bridgeFailure(error);
        state = "failed";
        lastError = failure;
        const outcome = { status: "failed", error: failure, notice: failureNotice(failure) };
        emit(notifyUser, outcome.notice);
        return { accepted: true, outcome, ...snapshot() };
      }

      if (disposed || requestId !== activeRequestId || state !== "in_flight") {
        return { accepted: false, disposed: true, ...snapshot() };
      }

      const outcome = classifyRoleSwitchResponse(response);
      if (outcome.status === "switched") {
        state = "applied";
        deliveryError = null;
      } else if (outcome.status === "switched_delivery_failed") {
        state = "delivery_warning";
        deliveryError = outcome.deliveryError;
      } else if (outcome.status === "pending_authority") {
        state = "pending_authority";
        waitOwner = outcome.waitOwner;
      } else {
        state = "failed";
        lastError = outcome.error;
      }
      emit(notifyUser, outcome.notice);
      return { accepted: true, outcome, ...snapshot() };
    },
    applyCoreResume({ labels, response, notifyUser = null }) {
      if (state !== "pending_authority") return { accepted: false, ...snapshot() };
      const outcome = classifyRoleSwitchResponse(response);
      const nextBadge = permissionRoleBadge(labels);
      if (outcome.status !== "switched" && outcome.status !== "switched_delivery_failed") {
        return { accepted: false, ...snapshot() };
      }
      if (!nextBadge.isSet || nextBadge.roleName !== outcome.roleName) {
        return { accepted: false, ...snapshot() };
      }
      badge = nextBadge;
      waitOwner = null;
      lastError = null;
      if (outcome.status === "switched") {
        state = "applied";
        deliveryError = null;
      } else {
        state = "delivery_warning";
        deliveryError = outcome.deliveryError;
      }
      emit(notifyUser, outcome.notice);
      return { accepted: true, outcome, ...snapshot() };
    },
    applyCoreDenial({ response, notifyUser = null }) {
      if (state !== "pending_authority") return { accepted: false, ...snapshot() };
      const outcome = classifyRoleSwitchResponse(response);
      if (outcome.status !== "failed") return { accepted: false, ...snapshot() };
      state = "failed";
      waitOwner = null;
      deliveryError = null;
      lastError = outcome.error;
      emit(notifyUser, outcome.notice);
      return { accepted: true, outcome, ...snapshot() };
    },
    dismissNotice() {
      if (state !== "applied" && state !== "delivery_warning" && state !== "failed") {
        return { accepted: false, ...snapshot() };
      }
      state = "idle";
      notice = null;
      waitOwner = null;
      deliveryError = null;
      lastError = null;
      return { accepted: true, ...snapshot() };
    },
    closeSidebar() {
      if (state !== "idle" && state !== "in_flight" && state !== "pending_authority") {
        return { accepted: false, ...snapshot() };
      }
      disposed = true;
      activeRequestId += 1;
      state = "disposed";
      notice = null;
      waitOwner = null;
      deliveryError = null;
      lastError = null;
      return { accepted: true, ...snapshot() };
    },
  };
}
