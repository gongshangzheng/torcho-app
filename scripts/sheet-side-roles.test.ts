import { expect, test } from "bun:test";
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const readRawMod = (path: string) =>
  readFile(new URL(`../defaults/mods/${path}`, import.meta.url), "utf8");

const stripModule = (source: string) =>
  source
    .replace(/^import[\s\S]*?from\s+["'][^"']+["'];\n/gm, "")
    .replace(/^export default class /gm, "class ")
    .replace(/^export /gm, "");

const rawRowMenuSource = await readRawMod("sheet-side-roles/row-menu.js");
const rawAgentsSource = await readRawMod("sheet-side-roles/agents.js");

const agentStatusSource = stripModule(await readRawMod("sheet-side-roles/agent-status.js"));
const rowKillSource = stripModule(await readRawMod("sheet-side-roles/row-kill.js"));
const permissionRolesSource = stripModule(await readRawMod("sheet-side-roles/permission-roles.js"));
const mainSource = stripModule(await readRawMod("sheet-side-roles/main.js"));
const agentsSource = stripModule(rawAgentsSource);
const rowMenuSource = stripModule(rawRowMenuSource);
const rolesModelSource = stripModule(await readRawMod("sheet-side-roles/roles-model.js"));
const parkSource = stripModule(await readRawMod("sheet-side-roles/park.js"));
const colorsSource = stripModule(await readRawMod("sheet-side-roles/agent-colors.js"));
const linksSource = stripModule(await readRawMod("sheet-side-roles/links.js"));
const peekSource = stripModule(await readRawMod("peek/main.js"));
const menuSource = stripModule(await readRawMod("menu/main.js"));
const win98DialogSource = stripModule(await readRawMod("win98/dialog.js"));
const nonDefaultAgentsSource = stripModule(await readRawMod("agents/main.js"));
const nonDefaultSheetSideSource = stripModule(await readRawMod("sheet-side/agents.js"));

const model = () =>
  new Function("terminals", `${agentStatusSource}; return { buildAgentModel, urgency, terminalState, backgroundKind, finishedOutcome, statusLabel, statusTooltip, activeStatus, isBranchActive, isExited, isLiveTerminal, EXIT_STATE };`)(() => []);

const rowKillModule = () =>
  new Function(`${rowKillSource}; return { isRemoteAddress, bindKillTarget, killEligibility, hasGuardedKillSchema, sameLiveInstance, classifyKillResult, checkGuardedKillSchema, verifyAndKillTarget };`)();

async function withFakeHc<T>(
  scriptBody: string,
  fn: (ctx: { root: string; logFile: string; runHc: (args: string[]) => Promise<{ code: number; stdout: string; stderr: string }> }) => Promise<T>,
): Promise<T> {
  const root = await mkdtemp(join(tmpdir(), "torcho-row-kill-"));
  const binDir = join(root, "bin");
  const logFile = join(root, "calls.log");
  await mkdir(binDir, { recursive: true });
  await writeFile(logFile, "");
  const hcPath = join(binDir, "hc");
  await writeFile(hcPath, `#!/bin/sh\n${scriptBody}\n`);
  await chmod(hcPath, 0o755);
  const runHc = async (args: string[]) => {
    const proc = Bun.spawn([hcPath, ...args], {
      env: { ...process.env, HC_LOG: logFile, HC_ROOT: root },
      stdout: "pipe",
      stderr: "pipe",
    });
    const [stdout, stderr, code] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
      proc.exited,
    ]);
    return { code, stdout, stderr };
  };
  try {
    return await fn({ root, logFile, runHc });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

type Node = {
  id: string;
  tag: string;
  src?: string;
  tooltip?: string;
  textColor?: string;
  cursor?: string;
  children: (Node | string)[];
  click?: (event?: unknown, cx?: any) => void;
  keyDown?: (event: unknown, cx: any) => void;
  mouseDown?: Record<string, (event?: unknown, cx?: any) => void>;
};

function makeNode(tag: string, src?: string) {
  const node: Node = { id: "", tag, src, children: [] };
  const el: any = new Proxy(node, {
    get: (_target, method) => {
      if (method === "node") return node;
      return (...args: any[]) => {
        if (method === "id") node.id = args[0];
        else if (method === "tooltip") node.tooltip = args[0];
        else if (method === "text_color") node.textColor = args[0];
        else if (method === "cursor_pointer") node.cursor = "pointer";
        else if (method === "on_click") node.click = args[0];
        else if (method === "on_key_down") node.keyDown = args[0];
        else if (method === "on_mouse_down") {
          node.mouseDown ??= {};
          node.mouseDown[args[0]] = args[1];
        } else if (method === "child") node.children.push(args[0]?.node ?? args[0]);
        else if (method === "children") node.children.push(...args[0].map((child: any) => child?.node ?? child));
        else if (method === "when" && args[0]) args[1](el);
        return el;
      };
    },
  });
  return el;
}

const element = (src?: string) => makeNode("el", src);

function findById(root: Node, id: string): Node | null {
  if (root.id === id) return root;
  for (const child of root.children) {
    if (typeof child === "object" && child !== null) {
      const hit = findById(child, id);
      if (hit) return hit;
    }
  }
  return null;
}

function textOf(node: Node | string): string {
  if (typeof node === "string") return node;
  if (!node || typeof node !== "object") return "";
  return (node.children ?? []).map(textOf).join("");
}

function collectIds(node: Node, out: string[] = []): string[] {
  if (node.id) out.push(node.id);
  for (const child of node.children) {
    if (typeof child === "object" && child !== null) collectIds(child, out);
  }
  return out;
}

function walk(node: Node, visit: (node: Node) => void) {
  if (!node || typeof node !== "object") return;
  visit(node);
  for (const child of node.children) {
    if (typeof child === "object" && child !== null) walk(child, visit);
  }
}

const theme = {
  popover: "#111",
  border: "#222",
  hover: "#333",
  selected: "#444",
  foreground: "#eee",
  muted: "#999",
  dim: "#666",
  done: "#0a0",
  accent: "#08f",
  chrome: "#000",
  input: "#555",
  working: "#fa0",
  blocked: "#f00",
  idle: "#777",
  raised: "#181818",
  surface: "#121212",
  ansi4: "#00f",
  ansi1: "#f00",
};

const ROLES = [
  { word: "executor", label: "Executor", letter: "E", color: "accent" },
  { word: "reviewer", label: "Reviewer", letter: "R", color: "done" },
];

function createRowMenu(
  options: Record<string, unknown>,
  state: {
    clipboard?: string;
    calls?: string[];
    closed?: string[];
    runs?: unknown[][];
    overlays?: any[];
    notices?: any[];
    notified?: number;
    terminals?: any[];
    hc?: (args: string[]) => Promise<{ code: number; stdout: string; stderr?: string }>;
    exec?: (command: string, args: string[], options?: unknown) => Promise<{ code: number; stdout: string; stderr?: string }>;
    hostSwitchPermissionRole?: (request: unknown) => Promise<unknown>;
  } = {},
) {
  const calls = state.calls ?? [];
  const closed = state.closed ?? [];
  const runs = state.runs ?? [];
  const overlays = state.overlays ?? [];
  const notices = state.notices ?? [];
  state.calls = calls;
  state.closed = closed;
  state.runs = runs;
  state.overlays = overlays;
  state.notices = notices;
  state.notified = state.notified ?? 0;

  const cx = {
    focus_handle: () => ({ focus() {} }),
    stop_propagation: () => calls.push("stop_propagation"),
    write_to_clipboard: (value: string) => {
      calls.push(`write_to_clipboard:${value}`);
      state.clipboard = value;
    },
    notify: () => {
      calls.push("notify");
      state.notified = (state.notified ?? 0) + 1;
    },
  };

  const deps = {
    div: () => makeNode("div"),
    svg: (src: string) => makeNode("svg", src),
    h_flex: () => makeNode("h_flex"),
    v_flex: () => makeNode("v_flex"),
    closeOverlay: (id: string) => {
      calls.push(`closeOverlay:${id}`);
      closed.push(id);
    },
    exec: state.exec ?? (async () => ({ code: 1, stdout: "", stderr: "unavailable" })),
    hc: state.hc ?? (async () => ({ code: 0, stdout: "", stderr: "" })),
    hostSwitchPermissionRole: state.hostSwitchPermissionRole ?? (async () => ({ ok: false, error: { kind: "bridge_unavailable", message: "unused", hint: "" } })),
    notify: (n: any) => notices.push(n),
    openOverlay: (spec: any) => overlays.push(spec),
    props: () => ({ overlay: "row-menu-overlay", ...options }),
    run: (...args: unknown[]) => runs.push(args),
    setShared: () => {},
    terminals: () => state.terminals ?? [],
    AGENT_COLORS: [["accent", "Blue"], ["done", "Green"]],
    agentColor: () => null,
    toggleAgentColor: () => {},
    setLinkedParent: () => {},
    roleChip: (_t: unknown, role: { letter: string }) => makeNode("div").child(role.letter),
    PARK_TIMEOUTS: [{ min: 30, label: "30 minutes" }],
    park: () => {},
    parkTimeout: () => 30,
    unpark: () => {},
    ROLES,
    roleOf: () => null,
  };

  const { RowMenu, KillConfirm, PermissionRoleMenu } = new Function(
    ...Object.keys(deps),
    `${rowKillSource}; ${permissionRolesSource}; ${rowMenuSource}; return { RowMenu, KillConfirm, PermissionRoleMenu };`,
  )(...Object.values(deps));

  const menu = new RowMenu(options, cx);
  return { menu, KillConfirm, PermissionRoleMenu, cx, state, render: () => menu.render(theme).node as Node };
}

function createKillConfirm(
  options: Record<string, unknown>,
  env: {
    terminals?: () => any[];
    hc: (args: string[]) => Promise<{ code: number; stdout: string; stderr?: string }>;
  },
) {
  const closed: string[] = [];
  const notices: any[] = [];
  const pending: Promise<void>[] = [];
  const cx = {
    focus_handle: () => ({ focus() {} }),
    stop_propagation: () => {},
    notify: () => {},
    spawn: (fn: (innerCx: any) => Promise<void>) => {
      pending.push(fn(cx));
    },
  };
  const deps = {
    div: () => makeNode("div"),
    svg: (src: string) => makeNode("svg", src),
    h_flex: () => makeNode("h_flex"),
    v_flex: () => makeNode("v_flex"),
    closeOverlay: (id: string) => closed.push(id),
    exec: async () => ({ code: 1, stdout: "", stderr: "unused" }),
    hc: env.hc,
    hostSwitchPermissionRole: async () => ({ ok: false, error: { kind: "bridge_unavailable", message: "unused", hint: "" } }),
    notify: (n: any) => notices.push(n),
    openOverlay: () => {},
    props: () => ({ overlay: "kill-confirm-overlay", ...options }),
    run: () => {},
    setShared: () => {},
    terminals: env.terminals ?? (() => []),
    AGENT_COLORS: [],
    agentColor: () => null,
    toggleAgentColor: () => {},
    setLinkedParent: () => {},
    roleChip: () => makeNode("div"),
    PARK_TIMEOUTS: [],
    park: () => {},
    parkTimeout: () => 30,
    unpark: () => {},
    ROLES,
    roleOf: () => null,
  };
  const { KillConfirm } = new Function(
    ...Object.keys(deps),
    `${rowKillSource}; ${permissionRolesSource}; ${rowMenuSource}; return { KillConfirm };`,
  )(...Object.values(deps));
  const dialog = new KillConfirm(options, cx);
  return {
    dialog,
    cx,
    closed,
    notices,
    flush: async () => { while (pending.length) await pending.shift(); },
    render: () => dialog.render(theme).node as Node,
  };
}

function createAgentList(focusedTerminal: string | null = null) {
  const overlays: any[] = [];
  const runs: unknown[][] = [];
  const calls: string[] = [];
  const cx = {
    stop_propagation: () => calls.push("stop_propagation"),
    notify: () => {},
    timer: { every() {}, after() {} },
    spawn() {},
  };
  const storage = new Map<string, string>();
  const deps = {
    div: () => makeNode("div"),
    image: (src: string) => makeNode("image", src),
    svg: (src: string) => makeNode("svg", src),
    h_flex: () => makeNode("h_flex"),
    v_flex: () => makeNode("v_flex"),
    agents: () => [],
    terminals: () => [],
    panes: () => [],
    focused: () => ({ terminal: focusedTerminal, agent: focusedTerminal }),
    spaces: () => [],
    hc: async () => ({ code: 0, stdout: "" }),
    notify: () => {},
    openOverlay: (spec: unknown) => overlays.push(spec),
    run: (...args: unknown[]) => runs.push(args),
    setAgentOrder: () => {},
    shared: () => null,
    setShared: () => {},
    checking: () => false,
    window: () => ({ visible: true }),
    layoutOptions: () => ({}),
    localStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    },
  };

  const factory = new Function(
    ...Object.keys(deps),
    `const { resolveRole, roleOf } = (() => { ${rolesModelSource}; return { resolveRole, roleOf }; })();
     const { AGENT_COLORS, agentColor, colorLabel, pruneAgentColors } = (() => { ${colorsSource}; return { AGENT_COLORS, agentColor, colorLabel, pruneAgentColors }; })();
     const { pruneLinks, readLinks, setLinkedParent } = (() => { ${linksSource}; return { pruneLinks, readLinks, setLinkedParent }; })();
     const { reconcileParked } = (() => { ${parkSource}; return { reconcileParked }; })();
     const { bindKillTarget } = (() => { ${rowKillSource}; return { bindKillTarget }; })();
     const { permissionRoleBadge } = (() => { ${permissionRolesSource}; return { permissionRoleBadge }; })();
     const { EXIT_STATE, activeStatus, buildAgentModel, isBranchActive, isExited, statusTooltip, terminalState, urgency } = (() => { ${agentStatusSource}; return { EXIT_STATE, activeStatus, buildAgentModel, isBranchActive, isExited, statusTooltip, terminalState, urgency }; })();
     ${agentsSource}
     return { AgentList };`,
  );
  const { AgentList } = factory(...Object.values(deps));
  const list = new AgentList(cx, false);
  list.parentOfAgent = new Map();
  list.colorOf = () => null;
  list.nestCandidates = () => [];
  list.changed = {};
  return { list, cx, overlays, runs, calls };
}

const liveAgent = (address: string, overrides: Record<string, unknown> = {}) => ({
  address,
  pane: `p-${address}`,
  tab: `tab-${address}`,
  space: "s1",
  space_name: "Project",
  program: { name: "Claude", key: "claude", agent: true },
  title: `Task ${address}`,
  status: "working",
  seq: 1,
  pinned: false,
  focused: false,
  labels: {},
  ...overrides,
});

function buildRows(
  list: any[],
  all: any[],
  focusedAddress: string | null = null,
  sort = "priority",
  rail = false,
  width = 268,
  sharedOverrides: Record<string, unknown> = {},
) {
  const writes: unknown[] = [];
  const overlays: any[] = [];
  const orders: string[][] = [];
  const sharedState: Record<string, unknown> = { "agents.sort": sort, ...sharedOverrides };
  const storageData = new Map<string, string>();
  const storage = {
    getItem: (k: string) => storageData.get(k) ?? null,
    setItem: (k: string, v: string) => storageData.set(k, v),
  };
  const globals = {
    div: () => makeNode("div"),
    image: (src: string) => makeNode("image", src),
    svg: (src: string) => makeNode("svg", src),
    h_flex: () => makeNode("h_flex"),
    v_flex: () => makeNode("v_flex"),
    localStorage: storage,
    agents: () => list,
    terminals: () => all,
    panes: () => list.map(a => ({ pane: a.pane, tab: a.tab, terminal: a.address, program: a.program, title: a.title, focused: a.focused })),
    focused: () => focusedAddress ? { agent: focusedAddress } : null,
    spaces: () => [{ id: "s1", name: "Project", tabs: list.map(a => ({ id: a.tab, name: a.address, named: true })) }],
    hc: async () => ({ code: 0 }),
    notify: () => {},
    openOverlay: (spec: any) => overlays.push(spec),
    run: (...args: unknown[]) => writes.push(args),
    setAgentOrder: (order: string[]) => orders.push(order),
    shared: (key: string) => sharedState[key],
    setShared: (key: string, value: unknown) => { sharedState[key] = value; },
    checking: () => false,
    window: () => ({ visible: true }),
    layoutOptions: () => ({}),
  };
  const factory = new Function(
    ...Object.keys(globals),
    `const { resolveRole, roleOf } = (() => { ${rolesModelSource}; return { resolveRole, roleOf }; })();
     const { AGENT_COLORS, agentColor, colorLabel, pruneAgentColors } = (() => { ${colorsSource}; return { AGENT_COLORS, agentColor, colorLabel, pruneAgentColors }; })();
     const { pruneLinks, readLinks, setLinkedParent } = (() => { ${linksSource}; return { pruneLinks, readLinks, setLinkedParent }; })();
     const { reconcileParked } = (() => { ${parkSource}; return { reconcileParked }; })();
     const { bindKillTarget } = (() => { ${rowKillSource}; return { bindKillTarget }; })();
     const { permissionRoleBadge } = (() => { ${permissionRolesSource}; return { permissionRoleBadge }; })();
     const { EXIT_STATE, activeStatus, buildAgentModel, isBranchActive, isExited, statusTooltip, terminalState, urgency } = (() => { ${agentStatusSource}; return { EXIT_STATE, activeStatus, buildAgentModel, isBranchActive, isExited, statusTooltip, terminalState, urgency }; })();
     ${agentsSource}
     return { AgentList };`,
  );
  const { AgentList } = factory(...Object.values(globals));
  const view = new AgentList({ timer: { every() {}, after() {} }, spawn() {} }, false);
  const tree = view.rows(theme, rail, width);
  const nodes = new Map<string, Node>();
  tree.forEach((item: any) => walk(item.node, node => { if (node.id) nodes.set(node.id, node); }));
  return { view, tree: tree.map((item: any) => item.node as Node), nodes, writes, overlays, sharedState, order: orders.at(-1) ?? [] };
}

// --- Wave 20: Torcho Terminal ID menu header & brand tests ---

test("row-menu uses approved Torcho Terminal ID label without hardcoded Herdr Core label", () => {
  expect(rawRowMenuSource).toContain("Torcho Terminal ID");
  expect(rawRowMenuSource).not.toContain("Herdr Core Terminal ID");
});

test("header renders above agent-colors for remote terminal ID with copy affordance", () => {
  const { render, state } = createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "remote/t7",
    terminalId: "remote/t7",
    parent: null,
  });
  const tree = render();
  const ids = collectIds(tree);
  expect(ids.indexOf("agent-terminal-id")).toBeGreaterThanOrEqual(0);
  expect(ids.indexOf("agent-terminal-id")).toBeLessThan(ids.indexOf("agent-colors"));
  expect(tree.children[0] && (tree.children[0] as Node).id).toBe("agent-terminal-id");

  const header = findById(tree, "agent-terminal-id")!;
  expect(textOf(header)).toContain("Torcho Terminal ID");
  expect(textOf(header)).toContain("remote/t7");
  expect(textOf(header)).not.toContain("Herdr Core Terminal ID");

  const value = findById(tree, "agent-terminal-value")!;
  expect(textOf(value)).toBe("remote/t7");
  expect(value.tooltip).toBe("remote/t7");

  const copy = findById(tree, "agent-terminal-copy")!;
  expect(copy.tooltip).toBe("Copy terminal ID");
  expect((copy.children[0] as Node).src).toBe("mods/workspace-chrome/files.svg");
  expect(state.clipboard).toBeUndefined();
});

test("copy trims surrounding whitespace, keeps menu open, stops propagation, and resets on reopen", () => {
  const shared = { clipboard: "initial" };
  const first = createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "t1",
    terminalId: "  t1 \t\n",
  }, shared);

  const firstTree = first.render();
  expect(textOf(findById(firstTree, "agent-terminal-value")!)).toBe("t1");
  expect(findById(firstTree, "agent-terminal-value")!.tooltip).toBe("t1");
  expect(shared.clipboard).toBe("initial");

  findById(firstTree, "agent-terminal-copy")!.click!(null, first.cx);
  expect(shared.clipboard).toBe("t1");
  expect(first.state.calls).toEqual(["stop_propagation", "write_to_clipboard:t1", "notify"]);
  expect(first.state.closed).toEqual([]);

  const copiedBtn = findById(first.render(), "agent-terminal-copy")!;
  expect(copiedBtn.tooltip).toBe("Copied");
  expect(copiedBtn.textColor).toBe(theme.done);
  expect((copiedBtn.children[0] as Node).src).toBe("mods/workspace-chrome/check.svg");

  const second = createRowMenu({
    roles: true,
    helper: true,
    address: "remote/t3",
    terminalId: "  remote/t3  ",
  }, { clipboard: shared.clipboard });

  const reopenedBtn = findById(second.render(), "agent-terminal-copy")!;
  expect(reopenedBtn.tooltip).toBe("Copy terminal ID");
  expect((reopenedBtn.children[0] as Node).src).toBe("mods/workspace-chrome/files.svg");
  expect(second.state.clipboard).toBe("t1");

  reopenedBtn.click!(null, second.cx);
  expect(second.state.clipboard).toBe("remote/t3");
  expect(second.state.calls).toEqual(["stop_propagation", "write_to_clipboard:remote/t3", "notify"]);
  expect(second.state.closed).toEqual([]);
  const secondCopied = findById(second.render(), "agent-terminal-copy")!;
  expect(secondCopied.tooltip).toBe("Copied");
  expect((secondCopied.children[0] as Node).src).toBe("mods/workspace-chrome/check.svg");
});

test("missing, blank, or non-string terminalId hides header and never falls back to address", () => {
  for (const terminalId of [undefined, null, "", "   \t\n ", 42, {}, ["t1"]]) {
    const { render, state } = createRowMenu({
      roles: true,
      address: "t9",
      pane: "p9",
      tab: "tab-9",
      parent: "t1",
      terminalId,
    });
    const tree = render();
    expect(findById(tree, "agent-terminal-id")).toBeNull();
    expect(findById(tree, "agent-terminal-value")).toBeNull();
    expect(findById(tree, "agent-terminal-copy")).toBeNull();
    expect(textOf(tree)).not.toContain("Torcho Terminal ID");
    expect((tree.children[0] as Node).id).toBe("agent-colors");
    expect(state.clipboard).toBeUndefined();
  }
});

test("existing top-level and helper menu items remain intact", () => {
  const topIds = collectIds(createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "remote/t7",
    terminalId: "remote/t7",
    parent: null,
  }).render());
  for (const id of ["agent-terminal-id", "agent-colors", "agent-role-E", "row-rename-tab", "row-nest", "row-park", "agent-row-auto", "row-kill"]) {
    expect(topIds).toContain(id);
  }
  expect(topIds).not.toContain("row-independent");

  const helperIds = collectIds(createRowMenu({
    roles: true,
    helper: true,
    address: "remote/t3",
    terminalId: "remote/t3",
  }).render());
  for (const id of ["agent-terminal-id", "agent-colors", "agent-role-E", "row-kill"]) {
    expect(helperIds).toContain(id);
  }
  for (const id of ["row-rename-tab", "row-nest", "row-independent", "row-park"]) {
    expect(helperIds).not.toContain(id);
  }
});

test("agent and helper row right-click bind their own terminalId and height without focus or peek", () => {
  const { list, cx, overlays, runs, calls } = createAgentList("t2");
  list.changed = {
    t1: { s: "idle", at: 0 },
    "remote/t7": { s: "idle", at: 0 },
    "   ": { s: "idle", at: 0 },
  };
  list.parentOfAgent = new Map([["t1", "t0"], ["remote/t7", null], ["   ", null]]);

  const topRow = list.row(
    theme,
    { address: "remote/t7", pane: "p7", tab: "tab-7", status: "idle", pinned: false, labels: {} },
    { label: "Top", detail: null },
    null,
    1000,
    true,
    false,
    false,
    false,
  ).node as Node;
  topRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    mod: "sheet-side-roles",
    kind: "popup",
    width: 268,
    height: 458,
    props: { roles: true, address: "remote/t7", terminalId: "remote/t7", parent: null },
  });

  const nestedRow = list.row(
    theme,
    { address: "t1", pane: "p1", tab: "tab-1", status: "idle", pinned: false, labels: {} },
    { label: "Child", detail: null },
    null,
    1000,
    true,
    false,
    false,
    false,
  ).node as Node;
  nestedRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 489,
    props: { roles: true, address: "t1", terminalId: "t1", parent: "t0" },
  });

  const blankRow = list.row(
    theme,
    { address: "   ", pane: "p0", tab: "tab-0", status: "idle", pinned: false, labels: {} },
    { label: "Blank", detail: null },
    null,
    1000,
    true,
    false,
    false,
    false,
  ).node as Node;
  blankRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 416,
    props: { roles: true, address: "   ", terminalId: "   " },
  });

  const exitedHelperRow = list.subRow(
    theme,
    "t1",
    { terminal: { address: "remote/t3", state: "finished", name: "helper", labels: {} }, state: "exited", exited: true, label: "Exited", lines: ["└"] },
    "t2",
    new Map(),
    true,
  ).node as Node;
  exitedHelperRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 40,
    props: { roles: true, helper: true, exited: true, address: "remote/t3", terminalId: "remote/t3" },
  });

  const liveHelperRow = list.subRow(
    theme,
    "t1",
    { terminal: { address: "remote/t3", state: "live", name: "live-helper", labels: {} }, state: "idle", exited: false, label: "Idle", lines: ["└"] },
    "t2",
    new Map(),
    true,
  ).node as Node;
  liveHelperRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 324,
    props: { roles: true, helper: true, exited: false, address: "remote/t3", terminalId: "remote/t3" },
  });

  const blankHelperRow = list.subRow(
    theme,
    "t1",
    { terminal: { address: " \t ", state: "live", name: "blank", labels: {} }, state: "idle", exited: false, label: "Idle", lines: ["└"] },
    "t2",
    new Map(),
    true,
  ).node as Node;
  blankHelperRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 282,
    props: { roles: true, helper: true, exited: false, address: " \t ", terminalId: " \t " },
  });

  expect(calls).toEqual(["stop_propagation", "stop_propagation", "stop_propagation", "stop_propagation", "stop_propagation", "stop_propagation"]);
  expect(runs).toEqual([]);
});

test("live eligible local row Kill… opens exact-target confirmation instead of running terminal.kill", () => {
  const { menu, render, cx, state } = createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "t7",
    terminalId: "t7",
    killTarget: { address: "t7", label: "Worker 7", isRemote: false, isLive: true, createdMs: 100, programStartedMs: 200 },
  });
  const items = menu.items();
  expect(items.at(-2)).toEqual({ kind: "separator" });
  expect(items.at(-1)).toMatchObject({ kind: "kill", id: "row-kill", label: "Kill…" });

  const tree = render();
  const kill = findById(tree, "row-kill")!;
  expect(kill).not.toBeNull();
  expect(textOf(kill)).toBe("Kill…");
  expect((kill.children[0] as Node).src).toBe("mods/workspace-chrome/x.svg");
  expect(kill.textColor).toBe(theme.foreground);
  kill.click!(null, cx);
  expect(state.closed).toEqual(["row-menu-overlay"]);
  expect(state.runs).toEqual([]);
  expect(state.overlays).toEqual([{
    mod: "sheet-side-roles",
    kind: "dialog",
    modal: true,
    width: 420,
    height: 220,
    props: {
      confirmKill: true,
      target: { address: "t7", label: "Worker 7", isRemote: false, isLive: true, createdMs: 100, programStartedMs: 200 },
    },
  }]);
});

test("live eligible local helper row Kill… targets only the helper and leaves parent actions out", () => {
  const { render, cx, state } = createRowMenu({
    roles: true,
    helper: true,
    exited: false,
    address: "t3",
    terminalId: "t3",
    killTarget: { address: "t3", label: "Helper 3", isRemote: false, isLive: true, createdMs: 10, programStartedMs: 20 },
  });
  const tree = render();
  const kill = findById(tree, "row-kill")!;
  expect(kill).not.toBeNull();
  expect(textOf(kill)).toBe("Kill…");
  for (const id of ["row-rename-tab", "row-nest", "row-independent", "row-park"]) {
    expect(findById(tree, id)).toBeNull();
  }
  kill.click!(null, cx);
  expect(state.closed).toEqual(["row-menu-overlay"]);
  expect(state.runs).toEqual([]);
  expect(state.overlays[0].props.target.address).toBe("t3");
});

test("remote row Kill is unavailable with reason while clipboard ID copy stays active", () => {
  const { menu, render, cx, state } = createRowMenu({
    roles: true,
    helper: true,
    address: "remote/t7",
    terminalId: "remote/t7",
    killTarget: { address: "remote/t7", label: "Remote", isRemote: true, isLive: true, createdMs: 10, programStartedMs: 20 },
  });
  const tree = render();
  const kill = findById(tree, "row-kill")!;
  expect(textOf(kill)).toBe("Kill unavailable");
  expect(kill.textColor).toBe(theme.dim);
  expect(textOf(findById(tree, "row-kill-reason")!)).toContain("remote");
  kill.click!(null, cx);
  expect(state.overlays).toEqual([]);
  expect(state.runs).toEqual([]);
  findById(tree, "agent-terminal-copy")!.click!(null, cx);
  expect(state.clipboard).toBe("remote/t7");
  expect(menu.items().at(-1).disabled).toBe(true);
});

test("row Kill is disabled without an address and keyboard navigation skips it", () => {
  const { menu, render, cx, state } = createRowMenu({
    roles: true,
    address: "  \t ",
    terminalId: "  \t ",
  });
  const tree = render();
  const kill = findById(tree, "row-kill")!;
  expect(kill).not.toBeNull();
  expect(kill.textColor).toBe(theme.dim);
  expect(kill.cursor).toBeUndefined();
  kill.click!(null, cx);
  expect(state.runs).toEqual([]);
  expect(state.closed).toEqual([]);

  const items = menu.items();
  const killIndex = items.findIndex(item => item.id === "row-kill");
  const next = menu.step(0, -1);
  expect(next).not.toBe(killIndex);
  expect(items[next].kind).not.toBe("separator");
  expect(items[next].disabled).toBeUndefined();
});

// --- Wave 21: Unified single-state lifecycle tests ---

test("terminalState synthesizes one lifecycle state and ignores stale status on finished records", () => {
  const { terminalState, EXIT_STATE } = model();
  expect(terminalState({ state: "live", status: "working" })).toBe("working");
  expect(terminalState({ state: "live", status: "idle" })).toBe("idle");
  expect(terminalState({ state: "live", status: "blocked" })).toBe("needs_you");
  expect(terminalState({ state: "live", status: "error" })).toBe("failed");
  expect(terminalState({ state: "live", status: "blocked", report: { state: "error" } }, "blocked")).toBe("failed");
  expect(terminalState({ state: "live", status: "blocked", report: { state: "blocked" } }, "blocked")).toBe("needs_you");
  expect(terminalState({ state: "live", status: "done" })).toBe("done");
  expect(terminalState({ state: "live", status: null })).toBe("running");
  expect(terminalState({ state: "live", status: "custom-unknown" })).toBe("running");
  for (const stale of ["working", "blocked", "error", "done", "running", "idle", null, undefined]) {
    expect(terminalState({ state: "finished", status: stale }, stale)).toBe(EXIT_STATE);
  }
});

test("exited helper exposes only single state field and stays excluded from aggregate and below.worst", () => {
  const { buildAgentModel } = model();
  const parent = { address: "t1", status: "idle" };
  const all = [
    { address: "t1", state: "live", status: "idle", parent: null },
    { address: "t3", state: "finished", status: "working", parent: "t1" },
    { address: "t4", state: "finished", status: "blocked", parent: "t1" },
  ];
  const built = buildAgentModel([parent], all, new Map(all.map(t => [t.address, t.parent])));
  const kids = built.helpers.get("t1");
  expect(kids).toHaveLength(2);
  expect(kids[0].state).toBe("exited");
  expect("status" in kids[0]).toBe(false);
  expect(kids[1].state).toBe("exited");
  expect("status" in kids[1]).toBe(false);
  expect(built.belowOf(parent)).toEqual({ count: 2, states: ["exited", "exited"], background: false, worst: null });
  expect(built.stateOf(parent)).toBe("idle");
  expect(built.sectionOf(parent)).toBe("idle");
  expect(built.parkState(parent)).toBe("idle");
});

test("live parent with mixed live and exited helpers excludes exited from worst and aggregate", () => {
  const { buildAgentModel } = model();
  const parent = { address: "t1", status: "working" };
  const all = [
    { address: "t1", state: "live", status: "working", parent: null },
    { address: "t2", state: "live", status: "working", parent: "t1" },
    { address: "t3", state: "finished", status: "blocked", parent: "t1" },
  ];
  const built = buildAgentModel([parent], all, new Map(all.map(t => [t.address, t.parent])));
  expect(built.belowOf(parent)).toEqual({ count: 2, states: ["working", "exited"], background: true, worst: "working" });
  expect(built.stateOf(parent)).toBe("working");
  expect(built.sectionOf(parent)).toBe("working");
  expect(built.parkState(parent)).toBe("working");
});

test("parentless exited, ordinary terminal child, and unknown state records are not promoted or attached", () => {
  const { buildAgentModel } = model();
  const parent = { address: "t1", status: "idle" };
  const all = [
    { address: "t1", state: "live", status: "idle", parent: null },
    { address: "t0", state: "live", status: null, parent: null },
    { address: "t5", state: "finished", status: null, parent: "t0" },
    { address: "t8", status: "working", parent: "t1" },
    { address: "t9", state: "finished", status: "working", parent: null },
  ];
  const built = buildAgentModel([parent], all, new Map(all.map(t => [t.address, t.parent])));
  expect(built.helpers.get("t1")).toEqual([]);
  expect(built.nested.size).toBe(0);
  expect(built.nestedAgents.size).toBe(0);
});

test("exited parent and intermediate helper never keep nested children and never promote them", () => {
  const { buildAgentModel } = model();
  const liveTop = { address: "t0", status: "idle" };
  const exitedParent = { address: "t1", status: "working" };
  const childUnderExited = { address: "t2", status: "working" };
  const all = [
    { address: "t0", state: "live", status: "idle", parent: null },
    { address: "t1", state: "finished", status: "working", parent: null },
    { address: "t2", state: "live", status: "working", parent: "t1" },
    { address: "t3", state: "finished", status: "working", parent: "t0" },
    { address: "t4", state: "live", status: "working", parent: "t3" },
  ];
  const built = buildAgentModel([liveTop, exitedParent, childUnderExited], all, new Map(all.map(t => [t.address, t.parent])));
  expect(built.helpers.get("t1")).toEqual([]);
  expect(built.childOf.get("t1")).toBeUndefined();
  expect(built.hiddenUnderExited.has("t2")).toBe(true);
  expect(built.helpers.get("t0").map((k: any) => k.terminal.address)).toEqual(["t3"]);
  expect(built.hiddenUnderExited.has("t4")).toBe(true);
  expect(built.belowOf(liveTop)).toEqual({ count: 1, states: ["exited"], background: false, worst: null });
  expect(built.stateOf(exitedParent)).toBe("exited");
  expect(built.sectionOf(exitedParent)).toBe("exited");
});

test("multi-level exited descendants under live ancestors preserve tree order and handle cycles", () => {
  const { buildAgentModel } = model();
  const parent = { address: "t1", status: "idle" };
  const child = { address: "t2", status: "idle" };
  const all = [
    { address: "t1", state: "live", status: "idle", parent: null },
    { address: "t2", state: "live", status: "idle", parent: "t1" },
    { address: "t3", state: "finished", status: "working", parent: "t2" },
    { address: "c1", state: "live", status: "idle", parent: "c2" },
    { address: "c2", state: "live", status: "idle", parent: "c1" },
  ];
  const built = buildAgentModel([parent, child], all, new Map(all.map(t => [t.address, t.parent])));
  expect(built.helpers.get("t2")[0].state).toBe("exited");
  expect(built.belowOf(child)).toEqual({ count: 1, states: ["exited"], background: false, worst: null });
  expect(built.stateOf(child)).toBe("idle");
  expect(built.parkState(child)).toBe("idle");
  expect(built.belowOf(parent)).toEqual({ count: 2, states: ["idle", "exited"], background: true, worst: "idle" });
  expect(built.sectionOf(parent)).toBe("background");
});

test("default sidebar renders exited helper dimmed with read-only right-click menu and no left-click action", () => {
  const all = [
    { address: "t1", state: "live", status: "working", parent: null, labels: {} },
    { address: "t2", state: "live", status: "working", parent: "t1", name: "live-worker", labels: {} },
    { address: "t3", state: "finished", status: "working", parent: "t1", name: "done-worker", labels: {} },
  ];
  for (const sort of ["priority", "grouped"]) {
    const { nodes, writes, overlays } = buildRows([liveAgent("t1")], all, "t1", sort);
    const ids = [...nodes.keys()];
    expect(ids.indexOf("agent-t1")).toBeGreaterThanOrEqual(0);
    expect(ids.indexOf("helper-t1-t2")).toBeGreaterThan(ids.indexOf("agent-t1"));
    expect(ids.indexOf("helper-t1-t3")).toBeGreaterThan(ids.indexOf("helper-t1-t2"));

    const exitedRow = nodes.get("helper-t1-t3")!;
    expect(exitedRow).toBeDefined();
    expect(exitedRow.tooltip).toContain("Exited (finished)");
    expect(textOf(exitedRow)).toContain("done-worker");
    let labelColor: string | undefined;
    let squareColor: string | undefined;
    walk(exitedRow, node => {
      if (textOf(node) === "done-worker" && node.textColor) labelColor = node.textColor;
      if (node.src === "mods/workspace-chrome/square.svg") squareColor = node.textColor;
    });
    expect(labelColor).toBe(theme.dim);
    expect(squareColor).toBe(theme.dim);
    expect(exitedRow.cursor).toBeUndefined();
    exitedRow.click!();
    expect(writes).toEqual([]);
    exitedRow.mouseDown!.right({}, { stop_propagation() {} });
    expect(overlays).toHaveLength(1);
    expect(overlays[0].props).toMatchObject({ roles: true, helper: true, exited: true, address: "t3", terminalId: "t3" });

    nodes.get("helper-t1-t2")!.click!();
    expect(writes).toEqual([["terminal.peek", { terminal: "t2" }]]);
  }
});

test("removed-parent orphans, parentless finished, ordinary children, multi-level trees, and cycles render safely without fake parents", () => {
  const { buildAgentModel } = model();
  const parent = { address: "t1", status: "idle" };
  const orphanAgent = { address: "t-orphan-agent", status: "idle" };
  const all = [
    { address: "t1", state: "live", status: "idle", parent: null, labels: {} },
    { address: "t0", state: "live", status: null, parent: null, labels: {} },
    { address: "t5", state: "finished", status: null, parent: "t0", name: "ordinary-child", labels: {} },
    { address: "t9", state: "finished", status: "working", parent: null, name: "parentless-done", labels: {} },
    // Parent "t-removed" is absent from both list and all while children briefly remain.
    { address: "t-orphan-finished", state: "finished", status: "working", parent: "t-removed", name: "orphan-done", labels: {} },
    { address: "t-orphan-live", state: "live", status: "working", parent: "t-removed", name: "orphan-live", labels: {} },
    { address: "t-orphan-agent", state: "live", status: "idle", parent: "t-removed", name: "orphan-agent", labels: {} },
    // Multi-level live helper -> finished descendant under live ancestor t1.
    { address: "t2", state: "live", status: "idle", parent: "t1", name: "mid-live", labels: {} },
    { address: "t3", state: "finished", status: "working", parent: "t2", name: "leaf-done", labels: {} },
    // Multi-level finished intermediate helper must stay a leaf without rendering descendants.
    { address: "t6", state: "finished", status: "working", parent: "t1", name: "mid-done", labels: {} },
    { address: "t7", state: "finished", status: "working", parent: "t6", name: "under-mid-done", labels: {} },
    { address: "t8", state: "live", status: "working", parent: "t7", name: "under-mid-done-live", labels: {} },
    // Cycle among live helper records must terminate cleanly.
    { address: "c1", state: "live", status: "idle", parent: "c2", name: "cycle-1", labels: {} },
    { address: "c2", state: "live", status: "idle", parent: "c1", name: "cycle-2", labels: {} },
  ];
  const parentOf = new Map(all.map(t => [t.address, t.parent]));
  const built = buildAgentModel([parent, orphanAgent], all, parentOf);
  expect(built.helpers.has("t-removed")).toBe(false);
  expect(built.childOf.has("t-removed")).toBe(false);
  expect(built.helpers.get("t1").map((k: any) => ({ addr: k.terminal.address, lines: k.lines, exited: k.exited }))).toEqual([
    { addr: "t2", lines: ["├"], exited: false },
    { addr: "t3", lines: ["│", "└"], exited: true },
    { addr: "t6", lines: ["└"], exited: true },
  ]);
  expect(built.hiddenUnderExited.has("t7")).toBe(true);
  for (const dropped of ["t5", "t9", "t-orphan-finished", "t-orphan-live", "t7", "t8", "c1", "c2"]) {
    expect(built.nested.has(dropped)).toBe(false);
  }

  const rendered = buildRows(
    [liveAgent("t1", { status: "idle" }), liveAgent("t-orphan-agent", { status: "idle" })],
    all,
    "t1",
    "priority",
    false,
  );
  // Expand the Idle section so t-orphan-agent is also checked when visible.
  rendered.nodes.get("agent-section-status-idle")!.click!(null, { notify() {} });
  const expanded = new Map<string, Node>();
  rendered.view.rows(theme, false, 268).forEach((item: any) => walk(item.node, node => { if (node.id) expanded.set(node.id, node); }));
  const ids = [...expanded.keys()];
  expect(ids.indexOf("agent-t1")).toBeGreaterThanOrEqual(0);
  expect(ids.indexOf("helper-t1-t2")).toBeGreaterThan(ids.indexOf("agent-t1"));
  expect(ids.indexOf("helper-t1-t3")).toBeGreaterThan(ids.indexOf("helper-t1-t2"));
  expect(ids.indexOf("helper-t1-t6")).toBeGreaterThan(ids.indexOf("helper-t1-t3"));
  // No top-level promotion, no fake parent, no finished/exited section, no descendants under finished intermediate node.
  for (const absent of [
    "agent-t-removed", "agent-t0", "agent-t2", "agent-t3", "agent-t5", "agent-t6", "agent-t7", "agent-t8", "agent-t9",
    "agent-t-orphan-finished", "agent-t-orphan-live", "agent-c1", "agent-c2",
    "helper-t1-t5", "helper-t1-t9", "helper-t1-t-orphan-finished", "helper-t1-t-orphan-live",
    "helper-t1-t7", "helper-t1-t8",
    "agent-section-status-exited", "agent-section-status-finished",
  ]) {
    expect(expanded.has(absent)).toBe(false);
  }
  expect(expanded.has("agent-t-orphan-agent")).toBe(true);
});

test("default sidebar excludes exited parent agents and children pointing to exited parents in wide, grouped, and rail modes", () => {
  const all = [
    { address: "t0", state: "live", status: "working", parent: null, labels: {} },
    { address: "t1", state: "finished", status: "working", parent: null, labels: {} },
    { address: "t2", state: "live", status: "working", parent: "t1", labels: {} },
  ];
  const wide = buildRows([liveAgent("t0"), liveAgent("t1"), liveAgent("t2")], all, "t0", "priority", false);
  expect(wide.nodes.has("agent-t0")).toBe(true);
  expect(wide.nodes.has("agent-t1")).toBe(false);
  expect(wide.nodes.has("agent-t2")).toBe(false);
  expect(wide.order).toEqual(["t0"]);

  const grouped = buildRows([liveAgent("t0", { status: "idle" }), liveAgent("t1"), liveAgent("t2")], all, "t0", "grouped", false);
  expect(grouped.nodes.has("agent-t0")).toBe(true);
  expect(grouped.nodes.has("agent-t1")).toBe(false);
  expect(grouped.nodes.has("agent-t2")).toBe(false);
  expect(grouped.order).toEqual(["t0"]);

  const rail = buildRows([liveAgent("t0"), liveAgent("t1"), liveAgent("t2")], all, "t0", "priority", true);
  expect(rail.nodes.has("agent-t0")).toBe(true);
  expect(rail.nodes.has("agent-t1")).toBe(false);
  expect(rail.nodes.has("agent-t2")).toBe(false);
});

test("exited RowMenu is strictly read-only and only allows copying Torcho Terminal ID", () => {
  const { render, cx, state } = createRowMenu({
    roles: true,
    helper: true,
    exited: true,
    address: "remote/t7",
    terminalId: "remote/t7",
    name: "Worker",
  });
  const tree = render();
  const ids = collectIds(tree);
  expect(textOf(findById(tree, "agent-terminal-id")!)).toContain("Torcho Terminal ID");
  expect(textOf(findById(tree, "agent-terminal-id")!)).toContain("remote/t7");
  for (const forbidden of ["agent-colors", "agent-role-E", "row-rename-tab", "row-nest", "row-independent", "row-park", "agent-row-auto", "row-kill"]) {
    expect(ids).not.toContain(forbidden);
  }
  findById(tree, "agent-terminal-copy")!.click!(null, cx);
  expect(state.clipboard).toBe("remote/t7");
  expect(state.closed).toEqual([]);
  tree.keyDown!({ key: "enter" }, cx);
  expect(state.closed).toEqual([]);
  tree.keyDown!({ key: "escape" }, cx);
  expect(state.closed).toEqual(["row-menu-overlay"]);
});

test("exited RowMenu without terminal ID renders read-only label with no mutating actions", () => {
  const tree = createRowMenu({ roles: true, helper: true, exited: true, address: "t3", terminalId: null, name: "Worker" }).render();
  expect(textOf(tree)).toContain("Exited (read-only)");
  expect(findById(tree, "agent-colors")).toBeNull();
  expect(findById(tree, "agent-terminal-copy")).toBeNull();
});

test("peek auto-closes when target exits and prevents keep or focus actions", () => {
  const mountPeek = (initialTerminals: any[], initialPanes: any[] = [], overlay = "peek-1", initialAgents: any[] = []) => {
    let current = initialTerminals;
    const closed: string[] = [];
    const ran: unknown[] = [];
    const globals = {
      View: class {}, div: () => element(), image: (s: string) => element(s), svg: (s: string) => element(s), h_flex: () => element(),
      agents: () => initialAgents,
      terminals: () => current,
      panes: () => initialPanes,
      spaces: () => [{ id: "s1", active: true, machine: null, tabs: [] }],
      run: (...args: unknown[]) => ran.push(args),
      theme: () => theme,
      props: () => ({ terminal: "t3", overlay }),
      closeOverlay: (id: string) => closed.push(id),
    };
    const Peek = new Function(...Object.keys(globals), `${peekSource}; return Peek;`)(...Object.values(globals));
    const peek = new Peek();
    peek.init({}, {});
    return { peek, closed, ran, setTerminals: (next: any[]) => { current = next; } };
  };

  // Live -> finished before render closes once and removes keep button.
  const first = mountPeek([{ address: "t3", state: "live", status: "working", name: "worker", parent: "t1" }]);
  expect(first.closed).toEqual([]);
  const liveTree = first.peek.render().node as Node;
  const keepBtn = findById(liveTree, "keep")!;
  expect(textOf(keepBtn)).toBe("↗ keep");

  first.setTerminals([{ address: "t3", state: "finished", status: "working", name: "worker", parent: "t1" }]);
  const exitedTree = first.peek.render().node as Node;
  expect(first.closed).toEqual(["peek-1"]);
  expect(findById(exitedTree, "keep")).toBeNull();
  first.peek.render();
  expect(first.closed).toEqual(["peek-1"]);
  keepBtn.click!();
  expect(first.ran).toEqual([]);

  // Click guard blocks terminal.keep when target finishes before re-render.
  const keepRace = mountPeek([{ address: "t3", state: "live", status: "working", name: "worker", parent: "t1" }], [], "peek-2");
  const keepRaceBtn = findById(keepRace.peek.render().node as Node, "keep")!;
  keepRace.setTerminals([{ address: "t3", state: "finished", status: "working", name: "worker", parent: "t1" }]);
  keepRaceBtn.click!();
  expect(keepRace.closed).toEqual(["peek-2"]);
  expect(keepRace.ran).toEqual([]);

  // Click guard blocks pane.focus ("go to") when a paned target finishes before re-render.
  const gotoRace = mountPeek(
    [{ address: "t3", state: "live", status: "working", name: "worker", parent: "t1" }],
    [{ pane: "p3", terminal: "t3", tab: "tab-3" }],
    "peek-3",
  );
  const gotoBtn = findById(gotoRace.peek.render().node as Node, "keep")!;
  expect(textOf(gotoBtn)).toBe("↗ go to");
  gotoRace.setTerminals([{ address: "t3", state: "finished", status: "working", name: "worker", parent: "t1" }]);
  gotoBtn.click!();
  expect(gotoRace.closed).toEqual(["peek-3"]);
  expect(gotoRace.ran).toEqual([]);

  // Opening peek on an already finished terminal auto-closes in init even if agents() is stale.
  const alreadyExited = mountPeek(
    [{ address: "t3", state: "finished", status: "working", name: "worker", parent: "t1" }],
    [],
    "peek-4",
    [{ address: "t3", status: "working" }],
  );
  expect(alreadyExited.closed).toEqual(["peek-4"]);
  expect(findById(alreadyExited.peek.render().node as Node, "keep")).toBeNull();
  expect(alreadyExited.closed).toEqual(["peek-4"]);
  expect(alreadyExited.ran).toEqual([]);
});

test("pane context menu omits Send back when parent is exited", () => {
  const buildMenuItems = (parentState: string | null | undefined) => {
    const parent = parentState === undefined
      ? { address: "t1", name: "parent", labels: {} }
      : { address: "t1", state: parentState, name: "parent", labels: {} };
    const globals = {
      View: class {}, div: () => element(), svg: (s: string) => element(s), v_flex: () => element(), h_flex: () => element(),
      run: () => {}, props: () => ({}), closeOverlay: () => {}, openOverlay: () => {},
      theme: () => theme, keys: () => [], window: () => ({ platform: "macos" }),
      terminals: () => [
        parent,
        { address: "t2", state: "live", parent: "t1", name: "child", labels: {} },
      ],
      spaces: () => [],
      panes: () => [{ pane: "p2", terminal: "t2", tab: "tab1" }],
      exec: async () => ({ code: 1, stdout: "" }),
    };
    const items = new Function(...Object.keys(globals), `${menuSource}; return items;`)(...Object.values(globals));
    return items({ tab: "pane", target: { pane: "p2", terminal: "t2" } }, null);
  };
  for (const nonLive of ["finished", "", null, undefined]) {
    const menuItems = buildMenuItems(nonLive);
    const labels = menuItems.map((it: any[]) => String(it[0]));
    expect(labels.some((label) => label.startsWith("Send back to"))).toBe(false);
    for (const kept of ["Rename", "Split right", "Split down", "Zoom", "Send right-clicks to pane", "Close pane"]) {
      expect(labels).toContain(kept);
    }
  }
  expect(buildMenuItems("live").some((it: any[]) => String(it[0]).startsWith("Send back to"))).toBe(true);
});

test("win98 dialog counts only live terminals in tasks and About with Torcho 98 branding", () => {
  const terminalsList = [
    { address: "t1", state: "live", status: "working", program: { name: "Claude" } },
    { address: "t2", state: "finished", status: "working", program: { name: "Claude" } },
    { address: "t3", state: "finished", status: "idle", program: { name: "Claude" } },
    { address: "t4", status: "idle", program: { name: "Claude" } },
  ];
  const globals = {
    View: class {}, div: () => element(), image: (s: string) => element(s), svg: (s: string) => element(s), h_flex: () => element(), v_flex: () => element(),
    terminals: () => terminalsList,
    agents: () => [{ address: "t1", status: "working" }],
    spaces: () => [],
    panes: () => [],
    updates: () => ({ app: { version: "1.0.0" } }),
    window: () => ({}),
    run: () => {},
    openOverlay: () => {},
    closeOverlay: () => {},
    props: () => ({}),
    theme: () => theme,
    ASSETS: "",
    button: () => element(),
    field: () => element(),
    icon: () => element(),
    sfx: () => {},
    frame: () => element(),
    inset: () => element(),
    outset: () => element(),
    divider: () => element(),
    etch: () => element(),
    userName: () => "User",
  };
  const Dialog = new Function(...Object.keys(globals), `${win98DialogSource}; return Dialog;`)(...Object.values(globals));
  const dlg = new Dialog();
  expect(dlg.tasks().map((t: any) => t.address)).toEqual(["t1"]);
  const aboutText = textOf(dlg.renderAbout((n: number) => n).node as Node);
  expect(aboutText).toContain("Torcho 98");
  expect(aboutText).toContain("Terminals running:  1");
  expect(aboutText).not.toContain("Terminals running:  4");
});

test("non-default agents and sheet-side layouts keep hiding exited helpers", () => {
  const Agents = new Function("View", `${nonDefaultAgentsSource}; return Agents;`)(class {});
  const a = new Agents();
  const all = [
    { address: "t1", state: "live", status: "idle", parent: null, labels: {} },
    { address: "t2", state: "live", status: "working", parent: "t1", labels: {} },
    { address: "t3", state: "finished", status: "working", parent: "t1", labels: {} },
    { address: "t4", state: "finished", status: "blocked", parent: "t1", labels: {} },
    { address: "t5", state: "", status: "blocked", parent: "t1", labels: {} },
    { address: "t6", status: "blocked", parent: "t1", labels: {} },
  ];
  expect(a.tree(all, "t1").map((row: any) => row.t.address)).toEqual(["t2"]);

  const globals = {
    div: () => element(), image: (s: string) => element(s), svg: (s: string) => element(s), h_flex: () => element(), v_flex: () => element(),
    agents: () => [liveAgent("t1", { status: "idle" })],
    terminals: () => all,
    panes: () => [],
    focused: () => null,
    spaces: () => [{ id: "s1", name: "Project", tabs: [{ id: "tab-t1", name: "t1", named: true }] }],
    hc: async () => ({ code: 0 }),
    notify: () => {},
    openOverlay: () => {},
    run: () => {},
    setAgentOrder: () => {},
    shared: () => "priority",
    setShared: () => {},
    checking: () => false,
    window: () => ({ visible: true }),
    layoutOptions: () => ({}),
    localStorage: { getItem: () => null, setItem() {} },
  };
  const { AgentList } = new Function(...Object.keys(globals), `${nonDefaultSheetSideSource}; return { AgentList };`)(...Object.values(globals));
  const view = new AgentList({ timer: { every() {}, after() {} }, spawn() {} }, false);
  const ids = view.rows(theme, false).flatMap((item: any) => collectIds(item.node as Node));
  expect(ids).toContain("helper-t1-t2");
  for (const hidden of ["helper-t1-t3", "helper-t1-t4", "helper-t1-t5", "helper-t1-t6"]) {
    expect(ids).not.toContain(hidden);
  }
  expect(ids).not.toContain("agent-section-status-blocked");
});

// --- Sidebar agent states & guarded row Kill coverage ---

test("Antigravity herdr.bg=paused yields Waiting over working, and clearing restores Working", () => {
  const { terminalState, backgroundKind } = model();
  const paused = { state: "live", status: "working", report: { state: "working" }, labels: { "herdr.bg": "paused" } };
  expect(backgroundKind(paused)).toBe("waiting");
  expect(terminalState(paused, "working")).toBe("waiting");

  const resumed = { state: "live", status: "working", report: { state: "working" }, labels: { "herdr.bg": "" } };
  expect(backgroundKind(resumed)).toBeNull();
  expect(terminalState(resumed, "working")).toBe("working");

  for (const off of ["", "0", "false", "no", "off", "OFF", "   "]) {
    expect(backgroundKind({ labels: { "herdr.bg": off } })).toBeNull();
  }
  expect(backgroundKind({ labels: { "herdr.bg": "1" } })).toBe("background");
});

test("Background, Waiting, Needs you, Failed, Idle, and Running stay distinct", () => {
  const { terminalState } = model();
  expect(terminalState({ state: "live", status: "idle", labels: { "herdr.bg": "1" } }, "idle")).toBe("background");
  expect(terminalState({ state: "live", status: "done", labels: { "herdr.bg": "1" } }, "done")).toBe("background");
  expect(terminalState({ state: "live", status: "idle", labels: { "herdr.bg": "paused" } }, "idle")).toBe("waiting");
  expect(terminalState({ state: "live", status: "blocked", report: { state: "blocked" }, labels: { "herdr.bg": "paused" } }, "blocked")).toBe("needs_you");
  expect(terminalState({ state: "live", status: "blocked", report: { state: "error" }, labels: { "herdr.bg": "1" } }, "blocked")).toBe("failed");
  expect(terminalState({ state: "live", status: "idle", labels: {} }, "idle")).toBe("idle");
  expect(terminalState({ state: "live", status: null, labels: {} }, null)).toBe("running");
  expect(terminalState({ state: "live", status: "done", report: { state: "done" } }, "idle")).toBe("idle");
  expect(terminalState({ state: "live", status: "done", report: { state: "done" } }, "done")).toBe("done");
});

test("finished records override stale reports with outcome-specific marks and exclude live urgency", () => {
  const { buildAgentModel } = model();
  const parent = { address: "p1", status: "idle" };
  const all = [
    { address: "p1", state: "live", status: "idle", parent: null },
    { address: "h-zero", state: "finished", status: "working", report: { state: "working" }, reason: "exited", exit_code: 0, signal: null, parent: "p1" },
    { address: "h-nonzero", state: "finished", status: "blocked", report: { state: "blocked" }, reason: "exited", exit_code: 2, signal: null, parent: "p1" },
    { address: "h-sig", state: "finished", status: "working", report: { state: "working" }, reason: "exited", exit_code: null, signal: "SIGTERM", parent: "p1" },
    { address: "h-killed", state: "finished", status: "blocked", report: { state: "blocked" }, reason: "killed", exit_code: 137, signal: "SIGKILL", parent: "p1" },
    { address: "h-unknown", state: "finished", status: "working", report: { state: "working" }, reason: "exited", parent: "p1" },
  ];
  const built = buildAgentModel([parent], all, new Map(all.map(t => [t.address, t.parent])));
  const kids = new Map(built.helpers.get("p1").map((k: any) => [k.terminal.address, k]));
  expect(kids.get("h-zero")).toMatchObject({ state: "done", exited: true, label: "Done" });
  expect(kids.get("h-nonzero")).toMatchObject({ state: "failed", exited: true, label: "Failed" });
  expect(kids.get("h-sig")).toMatchObject({ state: "failed", exited: true, label: "Failed" });
  expect(kids.get("h-killed")).toMatchObject({ state: "exited", exited: true, label: "Stopped" });
  expect(kids.get("h-unknown")).toMatchObject({ state: "exited", exited: true, label: "Exited" });
  expect(built.belowOf(parent)).toEqual({
    count: 5,
    states: ["exited", "exited", "exited", "exited", "exited"],
    background: false,
    worst: null,
  });
  expect(built.stateOf(parent)).toBe("idle");
  expect(built.sectionOf(parent)).toBe("idle");
  expect(built.parkState(parent)).toBe("idle");

  const rendered = buildRows([liveAgent("p1", { status: "idle" })], all, "p1", "priority", false, 268, { "idle.open": undefined });
  expect(rendered.nodes.has("agent-section-status-idle")).toBe(true);
  expect(rendered.nodes.has("agent-section-status-background")).toBe(false);
  expect(rendered.nodes.has("agent-section-status-needs_you")).toBe(false);
  expect(rendered.nodes.has("agent-section-status-failed")).toBe(false);

  rendered.nodes.get("agent-section-status-idle")!.click!(null, { notify() {} });
  const expanded = rendered.view.rows(theme, false, 268).map((i: any) => i.node as Node);
  const byId = new Map<string, Node>();
  expanded.forEach(item => walk(item, node => { if (node.id) byId.set(node.id, node); }));
  expect(byId.get("helper-p1-h-zero")!.tooltip).toContain("Done (finished)");
  expect(byId.get("helper-p1-h-nonzero")!.tooltip).toContain("Failed (finished)");
  expect(byId.get("helper-p1-h-sig")!.tooltip).toContain("Failed (finished)");
  expect(byId.get("helper-p1-h-killed")!.tooltip).toContain("Stopped (finished)");
  expect(byId.get("helper-p1-h-unknown")!.tooltip).toContain("Exited (finished)");
  expect(rendered.view.rows(theme, false, 268).length).toBeGreaterThan(0);

  const afterRemove = buildRows([liveAgent("p1", { status: "idle" })], all.filter(t => t.address !== "h-killed"), "p1", "priority", false);
  afterRemove.nodes.get("agent-section-status-idle")!.click!(null, { notify() {} });
  const idsAfter: string[] = [];
  afterRemove.view.rows(theme, false, 268).forEach((i: any) => walk(i.node, n => { if (n.id) idsAfter.push(n.id); }));
  expect(idsAfter).not.toContain("helper-p1-h-killed");
});

test("branch summary keeps parent own mark separate from live descendant urgency and fold forcing", () => {
  const { buildAgentModel } = model();
  const parent = { address: "p1", status: "idle" };
  const workingChild = { address: "h1", state: "live", status: "working", report: { state: "working" }, parent: "p1" };
  const all1 = [{ address: "p1", state: "live", status: "idle", parent: null }, workingChild];
  const m1 = buildAgentModel([parent], all1, new Map(all1.map(t => [t.address, t.parent])));
  expect(m1.ownState(parent)).toBe("idle");
  expect(m1.stateOf(parent)).toBe("background");
  expect(m1.sectionOf(parent)).toBe("background");

  const pausedParent = { address: "p1", status: "working" };
  const blockedChild = { address: "h1", state: "live", status: "blocked", report: { state: "blocked" }, parent: "p1" };
  const all2 = [
    { address: "p1", state: "live", status: "working", report: { state: "working" }, labels: { "herdr.bg": "paused" }, parent: null },
    blockedChild,
  ];
  const m2 = buildAgentModel([pausedParent], all2, new Map(all2.map(t => [t.address, t.parent])));
  expect(m2.ownState(pausedParent)).toBe("waiting");
  expect(m2.stateOf(pausedParent)).toBe("needs_you");
  expect(m2.belowOf(pausedParent).worst).toBe("needs_you");

  const rendered = buildRows([liveAgent("p1", { status: "working" })], all2, "p1", "priority", false);
  expect(rendered.nodes.has("agent-section-status-needs_you")).toBe(true);
  expect(rendered.nodes.has("helper-p1-h1")).toBe(true);
  expect(rendered.nodes.get("agent-p1")!.tooltip).toContain("Waiting (paused for background work)");
});

test("priority order matches Needs you > Failed > Working > Waiting > Background > Done > Idle == Running", () => {
  const { urgency } = model();
  expect(urgency("needs_you")).toBeGreaterThan(urgency("failed"));
  expect(urgency("failed")).toBeGreaterThan(urgency("working"));
  expect(urgency("working")).toBeGreaterThan(urgency("waiting"));
  expect(urgency("waiting")).toBeGreaterThan(urgency("background"));
  expect(urgency("background")).toBeGreaterThan(urgency("done"));
  expect(urgency("done")).toBeGreaterThan(urgency("idle"));
  expect(urgency("running")).toBe(urgency("idle"));
  expect(urgency("idle")).toBeGreaterThan(urgency("exited"));
});

test("auto-park and unpark respect Waiting, Background, Needs you, Failed, Done, and retained exits", () => {
  const makePark = new Function(
    "checking", "shared", "setShared",
    `${parkSource}; return { reconcileParked };`,
  );
  const store: Record<string, any> = {
    "agents.parkTimeoutMin": 30,
    "agents.parked": {
      "a-work": { at: 0, reason: "auto" },
      "a-need": { at: 0, reason: "auto" },
      "a-wait": { at: 0, reason: "auto" },
      "a-bg": { at: 0, reason: "auto" },
      "a-ret": { at: 0, reason: "auto" },
    },
    "agents.unparkedAt": {},
  };
  const states: Record<string, string> = {
    "a-work": "working",
    "a-need": "needs_you",
    "a-wait": "waiting",
    "a-bg": "background",
    "a-fail": "failed",
    "a-done": "done",
    "a-idle": "idle",
    "a-ret": "idle",
  };
  const list = Object.keys(states).map(address => ({ address, pinned: false, focused: false }));
  const now = 60 * 60 * 1000;
  const idleSince = { "a-fail": 0, "a-done": 0, "a-idle": 0, "a-ret": 0 };
  const { reconcileParked } = makePark(
    () => false,
    (k: string) => store[k],
    (k: string, v: any) => { store[k] = v; },
  );
  const parked = reconcileParked(list, (a: any) => states[a.address], now, idleSince);
  expect(parked["a-work"]).toBeUndefined();
  expect(parked["a-need"]).toBeUndefined();
  expect(parked["a-wait"]).toBeUndefined();
  expect(parked["a-bg"]).toBeUndefined();
  expect(parked["a-fail"]).toBeUndefined();
  expect(parked["a-done"]).toBeUndefined();
  expect(parked["a-idle"]).toBeDefined();
  expect(parked["a-ret"]).toBeDefined();
});

test("narrow 160px, default 268px, and rail render distinct glyphs with spinner only on Working and no hover Kill", () => {
  const agentsData = [
    liveAgent("a-need", { status: "blocked", title: "Very long role-tagged title needing attention" }),
    liveAgent("a-fail", { status: "blocked", title: "Failed turn" }),
    liveAgent("a-work", { status: "working", title: "Working task" }),
    liveAgent("a-wait", { status: "working", title: "Waiting task" }),
    liveAgent("a-bg", { status: "idle", title: "Background task" }),
    liveAgent("a-done", { status: "done", title: "Done task" }),
  ];
  const all = [
    { address: "a-need", state: "live", status: "blocked", report: { state: "blocked" }, parent: null, labels: {} },
    { address: "a-fail", state: "live", status: "error", report: { state: "error" }, parent: null, labels: {} },
    { address: "a-work", state: "live", status: "working", report: { state: "working" }, parent: null, labels: {} },
    { address: "a-wait", state: "live", status: "working", report: { state: "working" }, parent: null, labels: { "herdr.bg": "paused" } },
    { address: "a-bg", state: "live", status: "idle", report: { state: "idle" }, parent: null, labels: { "herdr.bg": "1" } },
    { address: "a-done", state: "live", status: "done", report: { state: "done" }, parent: null, labels: {} },
  ];

  const wide = buildRows(agentsData, all, null, "priority", false, 268);
  expect(textOf(wide.nodes.get("agent-a-need")!)).toContain("Needs you");
  const narrow = buildRows(agentsData, all, null, "priority", false, 160);
  expect(textOf(narrow.nodes.get("agent-a-need")!)).not.toContain("Needs you");
  expect(textOf(narrow.nodes.get("agent-a-need")!)).toContain("!");

  const collectSvgs = (node: Node) => {
    const out: string[] = [];
    walk(node, n => { if (n.src) out.push(n.src); });
    return out;
  };
  expect(collectSvgs(narrow.nodes.get("agent-a-fail")!)).toContain("mods/workspace-chrome/x.svg");
  expect(collectSvgs(narrow.nodes.get("agent-a-work")!)).toContain("mods/workspace-chrome/spinner.svg");
  expect(collectSvgs(narrow.nodes.get("agent-a-wait")!)).toContain("mods/workspace-chrome/clock.svg");
  expect(collectSvgs(narrow.nodes.get("agent-a-bg")!)).toContain("mods/workspace-chrome/layers.svg");
  expect(collectSvgs(narrow.nodes.get("agent-a-done")!)).toContain("mods/workspace-chrome/check.svg");
  for (const id of ["agent-a-need", "agent-a-fail", "agent-a-wait", "agent-a-bg", "agent-a-done"]) {
    expect(collectSvgs(narrow.nodes.get(id)!)).not.toContain("mods/workspace-chrome/spinner.svg");
  }
  const rail = buildRows(agentsData, all, null, "priority", true, 44);
  expect(rail.nodes.get("agent-a-wait")!.tooltip).toContain("Waiting (paused for background work)");
  expect(rail.nodes.get("agent-a-fail")!.tooltip).toContain("Failed (turn error)");
  expect(rail.nodes.get("agent-a-done")!.tooltip).toContain("Done (turn finished)");
  for (const id of narrow.nodes.keys()) {
    expect(id).not.toContain("kill");
  }
});

test("agentsTitle counts distinct live needs_you addresses and excludes error turns", () => {
  const globals = {
    View: class {}, div: () => element(), image: (s: string) => element(s), svg: (s: string) => element(s), h_flex: () => element(), v_flex: () => element(), ScrollHandle: { new: () => ({}) },
    agents: () => [
      { address: "t1", status: "blocked" },
      { address: "t1", status: "blocked" },
      { address: "t2", status: "blocked" },
      { address: "t3", status: "working" },
    ],
    terminals: () => [
      { address: "t1", state: "live", status: "blocked", report: { state: "blocked" } },
      { address: "t2", state: "live", status: "error", report: { state: "error" } },
      { address: "t3", state: "live", status: "working", report: { state: "working" } },
    ],
    checking: () => true, keys: () => [], layout: () => null, openOverlay: () => {}, props: () => ({}),
    run: () => {}, shared: () => "grouped", spaces: () => [], theme: () => theme, updates: () => ({ app: {} }), window: () => ({}),
    AgentList: class {}, groupedBySpace: () => true,
    SidebarMenu: class {}, formatShortcut: () => "", icon: () => element(),
    RowMenu: class {}, KillConfirm: class {}, NestMenu: class {}, SortMenu: class {}, SpaceList: class {},
    SIDEBAR: { id: "sidebar" }, DEFAULT_SIDEBAR_WIDTH: 268, expanded: () => true, findNode: () => null,
    sidebarMode: () => "fold", rememberWidth: () => {}, toggleSidebar: () => {},
  };
  const SheetSide = new Function(
    ...Object.keys(globals),
    `${agentStatusSource}; ${mainSource}; return SheetSide;`,
  )(...Object.values(globals));
  const title = textOf(new SheetSide().agentsTitle(theme).node as Node);
  expect(title).toContain("1 needs you");
});

test("guarded row Kill uses real hc executable, checks schema and instance, and sends one non-forced kill", async () => {
  const { bindKillTarget, hasGuardedKillSchema } = rowKillModule();
  expect(hasGuardedKillSchema({ methods: { "terminal.kill": { params: { properties: { terminal: {}, force: { type: "boolean" } } } } } })).toBe(true);
  expect(hasGuardedKillSchema({ methods: { "terminal.kill": { params: { properties: { terminal: {} } } } } })).toBe(false);

  const schemaJson = JSON.stringify({ methods: { "terminal.kill": { params: { properties: { terminal: { type: "string" }, force: { type: "boolean" } } } } } });
  const getJson = JSON.stringify({ address: "t3", state: "live", created_ms: 1000, program_started_ms: 2000 });
  const killJson = JSON.stringify({ address: "t3", state: "finished", reason: "killed" });
  const script = `
printf '%s\\n' "$*" >> "$HC_LOG"
case "$2" in
  schema) printf '%s' '${schemaJson}' ;;
  get) printf '%s' '${getJson}' ;;
  kill) printf '%s' '${killJson}' ;;
  *) exit 1 ;;
esac`;

  await withFakeHc(script, async ({ logFile, runHc }) => {
    const target = bindKillTarget({ address: "t3", state: "live", created_ms: 1000, program_started_ms: 2000 }, "Helper A");
    const appTerminals = [{ address: "t3", state: "live", created_ms: 1000, program_started_ms: 2000 }];
    const dlg = createKillConfirm({ confirmKill: true, target }, { terminals: () => appTerminals, hc: runHc });
    const tree = dlg.render();
    expect(textOf(findById(tree, "kill-confirm-id")!)).toBe("Terminal ID: t3");
    expect(dlg.dialog.focusTarget).toBe("cancel");
    dlg.dialog.confirm(dlg.cx);
    dlg.dialog.confirm(dlg.cx);
    await dlg.flush();

    expect(dlg.dialog.outcome).toMatchObject({ state: "stopped", title: "Terminal stopped" });
    const calls = (await readFile(logFile, "utf8")).trim().split("\n");
    expect(calls).toEqual(["--json schema", "--json get t3", "--json kill t3"]);
  });
});

test("guarded row Kill refuses unguarded schema, stale instance, Cancel/Escape, and run_bound without retry or force", async () => {
  const { bindKillTarget, verifyAndKillTarget, classifyKillResult } = rowKillModule();
  const target = bindKillTarget({ address: "t5", state: "live", created_ms: 10, program_started_ms: 20 }, "Worker");

  const unguardedScript = `
printf '%s\\n' "$*" >> "$HC_LOG"
if [ "$2" = "schema" ]; then
  printf '{"methods":{"terminal.kill":{"params":{"properties":{"terminal":{"type":"string"}}}}}}'
else
  exit 1
fi`;
  await withFakeHc(unguardedScript, async ({ logFile, runHc }) => {
    const res = await verifyAndKillTarget({
      target,
      runHc,
      getTerminals: () => [{ address: "t5", state: "live", created_ms: 10, program_started_ms: 20 }],
    });
    expect(res.state).toBe("failed_verify");
    expect(res.body).toContain("force parameter");
    expect((await readFile(logFile, "utf8")).trim().split("\n")).toEqual(["--json schema"]);
  });

  const staleScript = `
printf '%s\\n' "$*" >> "$HC_LOG"
case "$2" in
  schema) printf '{"methods":{"terminal.kill":{"params":{"properties":{"terminal":{},"force":{}}}}}}' ;;
  get) printf '{"address":"t5","state":"live","created_ms":10,"program_started_ms":99}' ;;
  *) exit 1 ;;
esac`;
  await withFakeHc(staleScript, async ({ logFile, runHc }) => {
    const dlg = createKillConfirm({ confirmKill: true, target }, {
      terminals: () => [{ address: "t5", state: "live", created_ms: 10, program_started_ms: 20 }],
      hc: runHc,
    });
    dlg.dialog.confirm(dlg.cx);
    await dlg.flush();
    expect(dlg.dialog.outcome.state).toBe("failed_verify");
    expect((await readFile(logFile, "utf8")).trim().split("\n")).toEqual(["--json schema", "--json get t5"]);
  });

  const runBoundScript = `
printf '%s\\n' "$*" >> "$HC_LOG"
case "$2" in
  schema) printf '{"methods":{"terminal.kill":{"params":{"properties":{"terminal":{},"force":{}}}}}}' ;;
  get) printf '{"address":"t5","state":"live","created_ms":10,"program_started_ms":20}' ;;
  kill) printf '{"error":{"kind":"run_bound","run_id":"run-42","attempt":3,"message":"active run","hint":"retry with --force"}}' >&2; exit 1 ;;
esac`;
  await withFakeHc(runBoundScript, async ({ logFile, runHc }) => {
    const dlg = createKillConfirm({ confirmKill: true, target }, {
      terminals: () => [{ address: "t5", state: "live", created_ms: 10, program_started_ms: 20 }],
      hc: runHc,
    });
    dlg.dialog.confirm(dlg.cx);
    await dlg.flush();
    expect(dlg.dialog.outcome).toMatchObject({ state: "refused", kind: "run_bound", runId: "run-42", attempt: 3 });
    expect(dlg.dialog.outcome.body).toContain("torcho run cancel run-42 --attempt 3");
    expect(dlg.dialog.outcome.body).not.toContain("--force");
    expect((await readFile(logFile, "utf8")).trim().split("\n")).toEqual(["--json schema", "--json get t5", "--json kill t5"]);
  });

  const cancelDlg = createKillConfirm({ confirmKill: true, target }, {
    terminals: () => [],
    hc: async () => { throw new Error("should not run"); },
  });
  cancelDlg.render().keyDown!({ key: "escape" }, cancelDlg.cx);
  expect(cancelDlg.closed).toEqual(["kill-confirm-overlay"]);

  expect(classifyKillResult({ code: 0, stdout: JSON.stringify({ address: "t5", state: "live" }), stderr: "" }, target).state).toBe("unconfirmed");
  expect(classifyKillResult({ code: 0, stdout: "not-json", stderr: "" }, target).state).toBe("unconfirmed");
  expect(classifyKillResult({ code: 0, stdout: JSON.stringify({ address: "t9", state: "finished" }), stderr: "" }, target).state).toBe("unconfirmed");
});

test("sidebar badges read only torcho.permission_role and row-menu opens PermissionRoleMenu through host bridge", async () => {
  expect(rawRowMenuSource).toContain("switchPermissionRole as hostSwitchPermissionRole");
  expect(rawRowMenuSource).not.toContain("torcho.permission_role=");
  for (const forbidden of ["coordinator.token", "parent_grant_id", "new_grant_id", "authority.role_switch_managed"]) {
    expect(rawRowMenuSource).not.toContain(forbidden);
    expect(rawAgentsSource).not.toContain(forbidden);
  }

  const withRole = buildRows(
    [liveAgent("t1", { labels: { "torcho.permission_role": "DocReviewer", "torcho.role": "planner", "torcho.perm": "worker" } })],
    [{ address: "t1", state: "live", labels: { "torcho.permission_role": "DocReviewer", "torcho.role": "planner", "torcho.perm": "worker" } }],
  );
  expect(textOf(withRole.nodes.get("perm-role-t1")!)).toBe("DocReviewer");
  expect(withRole.nodes.get("agent-t1")!.tooltip).toContain("Permission: DocReviewer");

  const unset = buildRows(
    [liveAgent("t2", { labels: { "torcho.role": "planner", "torcho.perm": "worker" } })],
    [{ address: "t2", state: "live", labels: { "torcho.role": "planner", "torcho.perm": "worker" } }],
  );
  expect(textOf(unset.nodes.get("perm-role-t2")!)).toBe("未设置");
  expect(unset.nodes.get("agent-t2")!.tooltip).toContain("Permission: 未设置");

  const { render, cx, state } = createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "t1",
    terminalId: "t1",
    killTarget: { address: "t1", label: "Worker 1", isRemote: false, isLive: true, createdMs: 10, programStartedMs: 20 },
  }, {
    terminals: [{ address: "t1", state: "live", labels: { "torcho.permission_role": "DocReviewer" } }],
  });
  const menuTree = render();
  const permItem = findById(menuTree, "row-permission-role")!;
  expect(permItem).not.toBeNull();
  expect(textOf(permItem)).toContain("Permission role: DocReviewer");
  permItem.click!(null, cx);
  expect(state.closed).toEqual(["row-menu-overlay"]);
  expect(state.overlays).toEqual([{
    mod: "sheet-side-roles",
    kind: "popup",
    width: 268,
    height: 260,
    props: { permissionRoles: true, address: "t1", terminalId: "t1" },
  }]);

  // Exercise PermissionRoleMenu end-to-end with real Bun.spawn catalog fixture + host bridge callback.
  const root = await mkdtemp(join(tmpdir(), "torcho-perm-menu-"));
  const binDir = join(root, "bin");
  await mkdir(binDir, { recursive: true });
  const torchoPath = join(binDir, "torcho");
  await writeFile(torchoPath, `#!/bin/sh
printf '{"checkout":"/repo","roles":[{"name":"Architect"},{"name":"DocReviewer"}]}'
`);
  await chmod(torchoPath, 0o755);
  try {
    let liveLabels: Record<string, string> = { "torcho.permission_role": "Architect" };
    const bridgeCalls: unknown[] = [];
    const notices: any[] = [];
    const closed: string[] = [];
    const pending: Promise<void>[] = [];
    const menuCx = {
      focus_handle: () => ({ focus() {} }),
      stop_propagation: () => {},
      notify: () => {},
      spawn: (fn: (innerCx: any) => Promise<void>) => { pending.push(fn(menuCx)); },
    };
    let nextBridgeResponse: unknown = {
      ok: true,
      role_name: "DocReviewer",
      notification_delivered: true,
      labels: { "torcho.permission_role": "DocReviewer" },
      message: "Switched",
    };
    const deps = {
      div: () => makeNode("div"),
      svg: (src: string) => makeNode("svg", src),
      h_flex: () => makeNode("h_flex"),
      v_flex: () => makeNode("v_flex"),
      closeOverlay: (id: string) => closed.push(id),
      exec: async (command: string, args: string[]) => {
        const proc = Bun.spawn([command, ...args], { env: { PATH: `${binDir}:/usr/bin:/bin` }, stdout: "pipe", stderr: "pipe" });
        const [stdout, stderr, code] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
        return { code, stdout, stderr };
      },
      hc: async () => { throw new Error("permission role menu must not call hc"); },
      hostSwitchPermissionRole: async (request: unknown) => {
        bridgeCalls.push(request);
        return nextBridgeResponse;
      },
      notify: (n: any) => notices.push(n),
      openOverlay: () => {},
      props: () => ({ overlay: "perm-overlay", permissionRoles: true, address: "t1", terminalId: "t1" }),
      run: () => {},
      setShared: () => {},
      terminals: () => [{ address: "t1", state: "live", labels: liveLabels }],
      AGENT_COLORS: [],
      agentColor: () => null,
      toggleAgentColor: () => {},
      setLinkedParent: () => {},
      roleChip: () => makeNode("div"),
      PARK_TIMEOUTS: [],
      park: () => {},
      parkTimeout: () => 30,
      unpark: () => {},
      ROLES,
      roleOf: () => null,
    };
    const { PermissionRoleMenu } = new Function(
      ...Object.keys(deps),
      `${rowKillSource}; ${permissionRolesSource}; ${rowMenuSource}; return { PermissionRoleMenu };`,
    )(...Object.values(deps));

    const permMenu = new PermissionRoleMenu({ address: "t1", terminalId: "t1" }, menuCx);
    while (pending.length) await pending.shift();
    let tree = permMenu.render(theme).node as Node;
    expect(textOf(findById(tree, "permission-role-badge")!)).toBe("Architect");
    expect(findById(tree, "permission-role-DocReviewer")).not.toBeNull();

    // Delivered switch waits for Core labels event to update the badge.
    findById(tree, "permission-role-DocReviewer")!.click!(null, menuCx);
    while (pending.length) await pending.shift();
    expect(bridgeCalls).toEqual([{ target: { terminal: "t1" }, role_name: "DocReviewer" }]);
    tree = permMenu.render(theme).node as Node;
    expect(textOf(findById(tree, "permission-role-badge")!)).toBe("Architect");
    expect(notices.at(-1)).toMatchObject({ level: "success" });

    liveLabels = { "torcho.permission_role": "DocReviewer" };
    tree = permMenu.render(theme).node as Node;
    expect(textOf(findById(tree, "permission-role-badge")!)).toBe("DocReviewer");
    expect(findById(tree, "permission-role-applied")).not.toBeNull();
    // Clicking another role before dismissing sends zero extra bridge calls.
    findById(tree, "permission-role-Architect")!.click!(null, menuCx);
    expect(bridgeCalls).toHaveLength(1);
    findById(tree, "permission-role-dismiss")!.click!(null, menuCx);
    tree = permMenu.render(theme).node as Node;
    expect(permMenu.controller.snapshot().state).toBe("idle");

    // Delivery failure renders warning banner (never applied) and blocks retry until dismissed.
    nextBridgeResponse = {
      ok: true,
      role_name: "Architect",
      notification_delivered: false,
      notification_error: "target terminal detached",
      labels: { "torcho.permission_role": "Architect" },
    };
    findById(tree, "permission-role-Architect")!.click!(null, menuCx);
    while (pending.length) await pending.shift();
    tree = permMenu.render(theme).node as Node;
    expect(findById(tree, "permission-role-applied")).toBeNull();
    expect(textOf(findById(tree, "permission-role-warning")!)).toContain("target terminal detached");
    expect(notices.at(-1)).toMatchObject({ level: "warning" });
    findById(tree, "permission-role-dismiss")!.click!(null, menuCx);
    tree = permMenu.render(theme).node as Node;
    expect(permMenu.controller.snapshot().state).toBe("idle");

    // Ambiguous grant refusal renders failure banner, leaves badge unchanged, and dismisses cleanly.
    nextBridgeResponse = {
      ok: false,
      error: { kind: "ambiguous_target_grant", message: "two grants match", hint: "inspect grants" },
    };
    findById(tree, "permission-role-Architect")!.click!(null, menuCx);
    while (pending.length) await pending.shift();
    tree = permMenu.render(theme).node as Node;
    expect(textOf(findById(tree, "permission-role-failure")!)).toContain("two grants match");
    expect(textOf(findById(tree, "permission-role-badge")!)).toBe("DocReviewer");
    expect(notices.at(-1)).toMatchObject({ level: "error", title: "Role switch refused: ambiguous grants" });
    findById(tree, "permission-role-dismiss")!.click!(null, menuCx);
    tree = permMenu.render(theme).node as Node;
    expect(permMenu.controller.snapshot().state).toBe("idle");

    // Verify needs_authority renders pending without dismiss or retry and Escape releases projection.
    nextBridgeResponse = {
      ok: false,
      error: { kind: "needs_authority", message: "owner approval needed", hint: "", wait_owner: "owner" },
    };
    findById(tree, "permission-role-Architect")!.click!(null, menuCx);
    while (pending.length) await pending.shift();
    tree = permMenu.render(theme).node as Node;
    expect(textOf(findById(tree, "permission-role-pending")!)).toContain("owner");
    expect(findById(tree, "permission-role-dismiss")).toBeNull();
    expect(textOf(findById(tree, "permission-role-badge")!)).toBe("DocReviewer");
    findById(tree, "permission-role-Architect")!.click!(null, menuCx);
    expect(bridgeCalls).toHaveLength(4);

    tree.keyDown!({ key: "escape" }, menuCx);
    expect(closed).toEqual(["perm-overlay"]);
    expect(permMenu.controller.snapshot().state).toBe("disposed");

    // Missing address fails fast instead of staying in loading state.
    const missingAddrMenu = new PermissionRoleMenu({ address: "  " }, menuCx);
    const missingTree = missingAddrMenu.render(theme).node as Node;
    expect(textOf(findById(missingTree, "permission-role-error")!)).toContain("Missing terminal address.");

    // Real non-zero torcho catalog subprocess renders JSON error envelope.
    await writeFile(torchoPath, `#!/bin/sh
printf '{"error":{"kind":"invalid_role_profile","message":"bad role","hint":"fix roles.json"}}' >&2
exit 1
`);
    await chmod(torchoPath, 0o755);
    const errorCatalogMenu = new PermissionRoleMenu({ address: "t1", terminalId: "t1" }, menuCx);
    while (pending.length) await pending.shift();
    const errTree = errorCatalogMenu.render(theme).node as Node;
    expect(textOf(findById(errTree, "permission-role-error")!)).toContain("invalid_role_profile");
    expect(textOf(findById(errTree, "permission-role-error")!)).toContain("fix roles.json");
    expect(notices.at(-1)).toMatchObject({ level: "error" });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
