const rank = { needs_you: 6, failed: 5, working: 4, waiting: 3, background: 2.5, done: 2, idle: 1, running: 1 };
const FALSE_BG = new Set(["", "0", "false", "no", "off"]);
export const urgency = state => rank[state] ?? 0;
export const activeStatus = state => state === "working";
export const EXIT_STATE = "exited";
export const isLiveTerminal = terminal => terminal?.state === "live";
export const isExited = terminal => terminal?.state === "finished";
export const isBranchActive = state =>
  state === "working" || state === "waiting" || state === "needs_you" || state === "background";

export function backgroundKind(terminal) {
  const value = terminal?.labels?.["herdr.bg"];
  if (typeof value !== "string") return null;
  const normalized = value.trim().toLowerCase();
  if (FALSE_BG.has(normalized)) return null;
  return normalized === "paused" ? "waiting" : "background";
}

function rawStatusWord(terminal) {
  const report = terminal?.report;
  if (typeof report === "string") return report;
  if (report && typeof report === "object" && typeof report.state === "string") return report.state;
  return null;
}

export function finishedOutcome(terminal) {
  if (terminal?.reason === "killed") return { state: EXIT_STATE, label: "Stopped" };
  const hasSignal = terminal?.signal !== null && terminal?.signal !== undefined && terminal?.signal !== "";
  const exitCode = typeof terminal?.exit_code === "number" ? terminal.exit_code : null;
  if (terminal?.reason === "signaled" || hasSignal || (exitCode !== null && exitCode !== 0)) {
    return { state: "failed", label: "Failed" };
  }
  if (exitCode === 0 && !hasSignal) {
    return { state: "done", label: "Done" };
  }
  return { state: EXIT_STATE, label: "Exited" };
}

export function statusLabel(state, exited = false, outcomeLabel = null) {
  if (exited) {
    if (outcomeLabel) return outcomeLabel;
    if (state === "done") return "Done";
    if (state === "failed") return "Failed";
    return "Exited";
  }
  switch (state) {
    case "needs_you": return "Needs you";
    case "failed": return "Failed";
    case "working": return "Working";
    case "waiting": return "Waiting";
    case "background": return "Background";
    case "done": return "Done";
    case "idle": return "Idle";
    default: return "Running";
  }
}

export function statusTooltip(state, exited = false, outcomeLabel = null) {
  const label = statusLabel(state, exited, outcomeLabel);
  if (exited) return `${label} (finished)`;
  if (state === "failed") return "Failed (turn error)";
  if (state === "done") return "Done (turn finished)";
  if (state === "waiting") return "Waiting (paused for background work)";
  return label;
}

// Synthesize one lifecycle state for UI consumers from a core terminal record
// and optional agent report so raw `state` and `status` are never exposed as
// dual fields. Core `finished` always ignores stale status reports.
export function terminalState(terminal, listedStatus) {
  if (isExited(terminal)) return finishedOutcome(terminal).state;
  const rawReport = rawStatusWord(terminal);
  if (rawReport === "blocked") return "needs_you";
  if (rawReport === "error") return "failed";
  const compatWord = listedStatus ?? terminal?.status;
  if (rawReport === null) {
    if (compatWord === "blocked") {
      return terminal?.status === "error" ? "failed" : "needs_you";
    }
    if (compatWord === "error") return "failed";
  }
  const bg = backgroundKind(terminal);
  if (bg === "waiting") return "waiting";
  const word = listedStatus ?? rawReport ?? terminal?.status;
  if (word === "working") return "working";
  if (bg === "background") return "background";
  if (word === "done") return "done";
  if (word === "idle") return "idle";
  return "running";
}

export function buildAgentModel(list, all, parentOf) {
  const listed = new Map(list.map(a => [a.address, a.status]));
  const terminals = new Map(all.map(t => [t.address, t]));
  const byAddress = new Map(list.map(a => [a.address, a]));
  const isLive = address => {
    const terminal = terminals.get(address);
    return terminal ? isLiveTerminal(terminal) : byAddress.has(address);
  };
  const isExitedAddress = address => isExited(terminals.get(address));
  const isExitedAgent = a => isExitedAddress(a?.address);
  const agentSet = new Set(list.map(a => a.address));
  const liveAgentSet = new Set(list.filter(a => isLive(a.address)).map(a => a.address));
  const families = new Map();
  const hiddenUnderExited = new Set();
  for (const k of all) {
    const parent = parentOf.get(k.address);
    if (!parent) continue;
    if (isExitedAddress(parent)) {
      hiddenUnderExited.add(k.address);
      continue;
    }
    if (!isLive(parent) || agentSet.has(k.address)) continue;
    if (!isLiveTerminal(k) && !isExited(k)) continue;
    if (!families.has(parent)) families.set(parent, []);
    families.get(parent).push(k);
  }
  const tree = (parent, lead = [], seen = new Set()) => {
    if (!isLive(parent)) return [];
    const members = (families.get(parent) ?? []).filter(k => !seen.has(k.address));
    return members.flatMap((k, i) => {
      const last = i === members.length - 1;
      const exited = isExited(k);
      const outcome = exited ? finishedOutcome(k) : null;
      const state = outcome ? outcome.state : terminalState(k, listed.get(k.address));
      const label = outcome ? outcome.label : statusLabel(state);
      const next = new Set(seen).add(k.address);
      return [
        { terminal: k, state, exited, label, lines: [...lead, last ? "└" : "├"] },
        ...(exited ? [] : tree(k.address, [...lead, last ? "" : "│"], next)),
      ];
    });
  };
  const helpers = new Map(list.map(a => [a.address, isLive(a.address) ? tree(a.address) : []]));
  const childOf = new Map();
  for (const a of list) {
    const parent = parentOf.get(a.address);
    if (!parent || parent === a.address) continue;
    if (isExitedAddress(parent)) {
      hiddenUnderExited.add(a.address);
      continue;
    }
    if (!liveAgentSet.has(parent) || isExitedAgent(a)) continue;
    if (!childOf.has(parent)) childOf.set(parent, []);
    childOf.get(parent).push(a);
  }
  const nestedAgents = new Set([...childOf.values()].flat().map(a => a.address));
  const nested = new Set([...helpers.values()].flatMap(ks => ks.map(k => k.terminal.address)));
  const isBackground = address => isLive(address) && backgroundKind(terminals.get(address)) === "background";
  const ownState = a => terminalState(terminals.get(a.address), a.status);
  const branchAggregate = (selfState, liveParts, deep) => {
    if (selfState === "needs_you" || liveParts.includes("needs_you")) return "needs_you";
    if (selfState === "idle" || selfState === "running" || selfState === "done") {
      return deep ? "background" : selfState;
    }
    return selfState;
  };
  const summary = new Map();
  const summarize = (address, seen = new Set()) => {
    const cached = summary.get(address);
    if (cached) return cached;
    const a = byAddress.get(address);
    if (!a || seen.has(address)) {
      return { state: null, aggregate: null, background: false, below: { count: 0, states: [], background: false, worst: null } };
    }
    if (isExitedAgent(a)) {
      const outcome = finishedOutcome(terminals.get(address));
      const exited = { state: outcome.state, aggregate: outcome.state, exited: true, background: false, below: { count: 0, states: [], background: false, worst: null } };
      summary.set(address, exited);
      return exited;
    }
    const selfState = ownState(a);
    const next = new Set(seen).add(address);
    const helperRows = helpers.get(address) ?? [];
    const parts = helperRows.map(k => k.exited ? EXIT_STATE : k.state === "done" ? "idle" : k.state);
    // Live descendants keep an Idle/Running/Done parent in Background without herdr.bg or OSC status.
    let deep = isBackground(address) || helperRows.some(k => !k.exited && isLive(k.terminal.address));
    for (const child of childOf.get(address) ?? []) {
      if (isExitedAgent(child)) {
        parts.push(EXIT_STATE);
        continue;
      }
      const sub = summarize(child.address, next);
      parts.push(sub.aggregate ?? ownState(child), ...sub.below.states);
      deep = deep || sub.background || isLive(child.address);
    }
    const liveParts = parts.filter(n => n !== EXIT_STATE);
    const below = {
      count: parts.length,
      states: parts,
      background: deep,
      worst: liveParts.reduce((top, n) => urgency(n) > urgency(top) ? n : top, null),
    };
    const result = {
      state: selfState,
      aggregate: branchAggregate(selfState, liveParts, deep),
      exited: false,
      background: deep,
      below,
    };
    summary.set(address, result);
    return result;
  };
  const stateOf = a => summarize(a.address).aggregate;
  const belowOf = a => summarize(a.address).below;
  const sectionOf = a => {
    const current = summarize(a.address);
    if (current.exited) return EXIT_STATE;
    const state = current.aggregate ?? "idle";
    return state === "running" ? "idle" : state;
  };
  const parkState = a => {
    const current = summarize(a.address);
    if (current.exited) return EXIT_STATE;
    return current.aggregate;
  };
  return { helpers, childOf, nestedAgents, nested, hiddenUnderExited, summarize, ownState, stateOf, belowOf, sectionOf, parkState, isExited: isExitedAgent };
}
