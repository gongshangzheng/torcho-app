import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const rowMenuSource = await readFile(new URL("../defaults/mods/sheet-side-roles/row-menu.js", import.meta.url), "utf8");
const agentsSource = await readFile(new URL("../defaults/mods/sheet-side-roles/agents.js", import.meta.url), "utf8");

type Node = {
  id: string;
  tag: string;
  src?: string;
  tooltip?: string;
  textColor?: string;
  children: (Node | string)[];
  click?: (event: unknown, cx: any) => void;
  mouseDown?: Record<string, (event: unknown, cx: any) => void>;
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
        else if (method === "on_click") node.click = args[0];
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
  return node.children.map(textOf).join("");
}

function collectIds(node: Node, out: string[] = []): string[] {
  if (node.id) out.push(node.id);
  for (const child of node.children) {
    if (typeof child === "object" && child !== null) collectIds(child, out);
  }
  return out;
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
};

const ROLES = [
  { word: "executor", label: "Executor", letter: "E", color: "accent" },
  { word: "reviewer", label: "Reviewer", letter: "R", color: "done" },
];

function createRowMenu(options: Record<string, unknown>, state: { clipboard?: string; calls?: string[]; closed?: string[]; runs?: unknown[][]; notified?: number } = {}) {
  const calls = state.calls ?? [];
  const closed = state.closed ?? [];
  const runs = state.runs ?? [];
  state.calls = calls;
  state.closed = closed;
  state.runs = runs;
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
    hc: async () => ({ code: 0, stdout: "" }),
    openOverlay: () => {},
    props: () => ({ overlay: "row-menu-overlay", ...options }),
    run: (...args: unknown[]) => runs.push(args),
    setShared: () => {},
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

  const RowMenu = new Function(
    ...Object.keys(deps),
    `${rowMenuSource.replace(/^import .*;\n/gm, "").replace("export class RowMenu", "return class RowMenu")}`,
  )(...Object.values(deps));

  const menu = new RowMenu(options, cx);
  return { menu, cx, state, render: () => menu.render(theme).node as Node };
}

function createAgentList(focusedTerminal: string | null = null) {
  const overlays: any[] = [];
  const runs: unknown[][] = [];
  const calls: string[] = [];
  const cx = {
    stop_propagation: () => calls.push("stop_propagation"),
    notify: () => {},
    timer: { every() {}, after() {} },
  };
  const storage = new Map<string, string>();
  const deps = {
    div: () => makeNode("div"),
    image: (src: string) => makeNode("image", src),
    svg: (src: string) => makeNode("svg", src),
    h_flex: () => makeNode("h_flex"),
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
    window: () => ({ visible: true }),
    layoutOptions: () => ({}),
    localStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    },
    resolveRole: () => ROLES[0],
    roleOf: () => null,
    reconcileParked: () => ({}),
    activeStatus: (status: string) => status === "working" || status === "running",
    buildAgentModel: () => ({}),
    urgency: () => 0,
    AGENT_COLORS: [["accent", "Blue"]],
    agentColor: () => null,
    colorLabel: (token: string) => token,
    pruneAgentColors: () => {},
    pruneLinks: () => {},
    readLinks: () => ({}),
    setLinkedParent: () => {},
  };

  const AgentList = new Function(
    ...Object.keys(deps),
    `${agentsSource
      .replace(/^import .*;\n/gm, "")
      .replace("export class AgentList", "return class AgentList")
      .replace(/^export (?=(?:const|function|let|var|class)\b)/gm, "")}`,
  )(...Object.values(deps));

  const list = new AgentList(cx, false);
  list.parentOfAgent = new Map();
  list.colorOf = () => null;
  list.nestCandidates = () => [];
  list.changed = {};
  return { list, cx, overlays, runs, calls };
}

test("row-menu uses approved Torcho Terminal ID label without hardcoded Herdr Core label", () => {
  expect(rowMenuSource).toContain("Torcho Terminal ID");
  expect(rowMenuSource).not.toContain("Herdr Core Terminal ID");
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
  expect(tree.children[0].id).toBe("agent-terminal-id");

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

  const copiedTree = first.render();
  const copiedBtn = findById(copiedTree, "agent-terminal-copy")!;
  expect(copiedBtn.tooltip).toBe("Copied");
  expect(copiedBtn.textColor).toBe(theme.done);
  expect((copiedBtn.children[0] as Node).src).toBe("mods/workspace-chrome/check.svg");

  const second = createRowMenu({
    roles: true,
    helper: true,
    address: "remote/t3",
    terminalId: "  remote/t3  ",
  }, { clipboard: shared.clipboard });

  const reopenedTree = second.render();
  const reopenedBtn = findById(reopenedTree, "agent-terminal-copy")!;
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
    expect(tree.children[0].id).toBe("agent-colors");
    expect(state.clipboard).toBeUndefined();
  }
});

test("existing top-level and helper menu items remain intact", () => {
  const top = createRowMenu({
    roles: true,
    pane: "p1",
    tab: "tab-1",
    address: "remote/t7",
    terminalId: "remote/t7",
    parent: null,
  });
  const topIds = collectIds(top.render());
  expect(topIds).toContain("agent-terminal-id");
  expect(topIds).toContain("agent-colors");
  expect(topIds).toContain("agent-role-E");
  expect(topIds).toContain("row-rename-tab");
  expect(topIds).toContain("row-nest");
  expect(topIds).toContain("row-park");
  expect(topIds).toContain("agent-row-auto");
  expect(topIds).not.toContain("row-independent");

  const helper = createRowMenu({
    roles: true,
    helper: true,
    address: "remote/t3",
    terminalId: "remote/t3",
  });
  const helperIds = collectIds(helper.render());
  expect(helperIds).toContain("agent-terminal-id");
  expect(helperIds).toContain("agent-colors");
  expect(helperIds).toContain("agent-role-E");
  expect(helperIds).not.toContain("row-rename-tab");
  expect(helperIds).not.toContain("row-nest");
  expect(helperIds).not.toContain("row-independent");
  expect(helperIds).not.toContain("row-park");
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
    height: 400,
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
    height: 431,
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
    height: 358,
    props: { roles: true, address: "   ", terminalId: "   " },
  });

  const finishedHelperRow = list.subRow(
    theme,
    "t1",
    { terminal: { address: "remote/t3", state: "finished", name: "helper", labels: {} }, status: "done", lines: ["└"] },
    "t2",
    new Map(),
    true,
  ).node as Node;
  finishedHelperRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 266,
    props: { roles: true, helper: true, address: "remote/t3", terminalId: "remote/t3" },
  });

  const blankHelperRow = list.subRow(
    theme,
    "t1",
    { terminal: { address: " \t ", state: "live", name: "blank", labels: {} }, status: "idle", lines: ["└"] },
    "t2",
    new Map(),
    true,
  ).node as Node;
  blankHelperRow.mouseDown!.right(null, cx);
  expect(overlays.at(-1)).toMatchObject({
    height: 224,
    props: { roles: true, helper: true, address: " \t ", terminalId: " \t " },
  });

  expect(calls).toEqual(["stop_propagation", "stop_propagation", "stop_propagation", "stop_propagation", "stop_propagation"]);
  expect(runs).toEqual([]);
});
