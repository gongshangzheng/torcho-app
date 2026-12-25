const rank = { blocked: 4, done: 3, working: 2, background: 1.5, idle: 1 };
export const urgency = state => rank[state] ?? 0;
// Helper terminals that report no OSC state word are still live processes; the
// row shows them as running without letting them outrank a reported state.
export const activeStatus = state => state === "working" || state === "running";
export const EXIT_STATE = "exited";
export const isLiveTerminal = terminal => terminal?.state === "live";
export const isExited = terminal => terminal?.state === "finished";

// Synthesize one lifecycle state for UI consumers from a core terminal record
// and optional agent report so raw `state` and `status` are never exposed as
// dual fields. Core `finished` always yields `exited`, ignoring stale `status`.
export function terminalState(terminal, listedStatus) {
  if (isExited(terminal)) return EXIT_STATE;
  const raw = listedStatus ?? terminal?.status;
  if (raw === "error" || raw === "blocked") return "blocked";
  if (raw === "working") return "working";
  if (raw === "done") return "done";
  if (raw === "idle") return "idle";
  return raw || "running";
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
      const state = terminalState(k, listed.get(k.address));
      const next = new Set(seen).add(k.address);
      return [
        { terminal: k, state, lines: [...lead, last ? "└" : "├"] },
        ...(state === EXIT_STATE ? [] : tree(k.address, [...lead, last ? "" : "│"], next)),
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
  const background = new Set(all.filter(t => {
    const value = t.labels?.["herdr.bg"];
    return typeof value === "string" && !["", "0", "false", "no", "off"].includes(value.toLowerCase());
  }).map(t => t.address));
  const isBackground = address => isLive(address) && background.has(address);
  const ownState = a => terminalState(terminals.get(a.address), a.status);
  const summary = new Map();
  const summarize = (address, seen = new Set()) => {
    const cached = summary.get(address);
    if (cached) return cached;
    const a = byAddress.get(address);
    if (!a || seen.has(address)) {
      return { state: null, aggregate: null, background: false, below: { count: 0, states: [], background: false, worst: null } };
    }
    const selfState = ownState(a);
    if (selfState === EXIT_STATE) {
      const exited = { state: EXIT_STATE, aggregate: EXIT_STATE, background: false, below: { count: 0, states: [], background: false, worst: null } };
      summary.set(address, exited);
      return exited;
    }
    const next = new Set(seen).add(address);
    const helperRows = helpers.get(address) ?? [];
    const parts = helperRows.map(k => k.state === EXIT_STATE ? EXIT_STATE : k.state === "done" ? "idle" : k.state);
    // Live descendants keep a finished-reporting parent in Background without herdr.bg or OSC status.
    let deep = isBackground(address) || helperRows.some(k => k.state !== EXIT_STATE && isLive(k.terminal.address));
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
      aggregate: [selfState, ...liveParts].reduce((top, n) => urgency(n) > urgency(top) ? n : top, null),
      background: deep,
      below,
    };
    summary.set(address, result);
    return result;
  };
  const stateOf = a => summarize(a.address).aggregate;
  const belowOf = a => summarize(a.address).below;
  const sectionOf = a => {
    const state = stateOf(a) ?? "idle";
    if (state === EXIT_STATE) return EXIT_STATE;
    return state === "idle" && summarize(a.address).background ? "background" : state;
  };
  const parkState = a => {
    const current = summarize(a.address);
    if (current.state === EXIT_STATE) return EXIT_STATE;
    return current.background ? "working" : current.aggregate;
  };
  return { helpers, childOf, nestedAgents, nested, hiddenUnderExited, summarize, ownState, stateOf, belowOf, sectionOf, parkState, isExited: isExitedAgent };
}
