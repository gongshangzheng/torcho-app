import { expect, test } from "bun:test";
import { cp, mkdir, mkdtemp, readFile, rename, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  BRIDGE_PROTOCOL_VERSION,
  COMPUTE_API_VERSION,
  computeSnapshot,
  criteriaDigestSha256,
  WIKI_TOOLBAR_GUIDANCE,
  isV1InputFile,
  normalizeOrgTaskCriteria,
  resolveChangeTitle,
  resolveTaskGraphProps,
  revisionSha256,
  validateComputeResponseV1,
  validateRelativePath,
} from "../defaults/mods/task-graph/contract.js";
import {
  buildTaskGraphAssets,
  verifyTaskGraphAssets,
  verifyTaskGraphPackage,
} from "./task-graph-assets.mjs";

const repoRoot = fileURLToPath(new URL("../", import.meta.url));

class MockElement {
  nodes: MockElement[] = [];
  calls: Record<string, any[]> = {};
  constructor() {
    const proxy: MockElement = new Proxy(this, {
      get: (target, key: string) =>
        key in target
          ? (target as any)[key]
          : (...args: any[]) => {
              if (key === "child") target.nodes.push(args[0]);
              else if (key === "children") target.nodes.push(...args[0]);
              else if (key === "when") {
                if (args[0]) args[1](proxy);
              } else target.calls[key] = args;
              return proxy;
            },
    });
    return proxy;
  }
}

function findById(node: any, id: string): MockElement | undefined {
  if (!node || typeof node !== "object") return undefined;
  if (node.calls?.id?.[0] === id) return node;
  for (const child of node.nodes ?? []) {
    const found = findById(child, id);
    if (found) return found;
  }
  return undefined;
}

function containsText(node: any, text: string): boolean {
  if (typeof node === "string") return node.includes(text);
  if (!node || typeof node !== "object") return false;
  for (const child of node.nodes ?? []) {
    if (containsText(child, text)) return true;
  }
  return false;
}

async function loadTaskGraphView(rawProps: Record<string, unknown>, onRun: (name: string, args: unknown) => void) {
  const source = await readFile(new URL("../defaults/mods/task-graph/main.js", import.meta.url), "utf8");
  const body = source
    .replace(/^import .*;\n/gm, "")
    .replace("export default class TaskGraph", "class TaskGraph");
  const element = () => new MockElement();
  const TaskGraph = new Function(
    "View",
    "div",
    "v_flex",
    "h_flex",
    "props",
    "run",
    "theme",
    "window",
    "WIKI_TOOLBAR_GUIDANCE",
    "resolveTaskGraphProps",
    `${body}\nreturn TaskGraph;`,
  )(
    class {},
    element,
    element,
    element,
    () => rawProps,
    onRun,
    () => ({
      background: "#000",
      surface: "#111",
      border: "#222",
      foreground: "#fff",
      muted: "#aaa",
      dim: "#888",
      blocked: "#f55",
    }),
    () => ({ platform: "macos" }),
    WIKI_TOOLBAR_GUIDANCE,
    resolveTaskGraphProps,
  );
  return new TaskGraph();
}

test("task-graph mod manifest is place=none", async () => {
  const manifest = JSON.parse(
    await readFile(new URL("../defaults/mods/task-graph/mod.json", import.meta.url), "utf8"),
  );
  expect(manifest).toEqual({ place: "none" });
});

test("task-graph mod sources exclude Node-only modules and legacy commands", async () => {
  const sources = await Promise.all([
    readFile(new URL("../defaults/mods/task-graph/contract.js", import.meta.url), "utf8"),
    readFile(new URL("../defaults/mods/task-graph/main.js", import.meta.url), "utf8"),
  ]);
  for (const source of sources) {
    expect(source).not.toMatch(/\b(node:crypto|org-task-graph-changes)\b/);
    expect(source).not.toMatch(/from\s+["'](fs|os|path|process|node:[^"']+)["']/);
    expect(source).not.toMatch(/\bBuffer\b/);
    expect(source).not.toMatch(/\btask_graph\.(open|close|status)\b/);
  }
  expect(sources[1]).not.toMatch(/\bwriteTextFile\b/);
});

test("contract versions and v1 input boundaries", () => {
  expect(COMPUTE_API_VERSION).toBe(1);
  expect(BRIDGE_PROTOCOL_VERSION).toBe(1);
  expect(isV1InputFile("tasks.org")).toBe(true);
  expect(isV1InputFile("decisions.yaml")).toBe(false);
});

test("explicit props validation rejects missing or traversing values", () => {
  expect(resolveTaskGraphProps({ root: "/repo", change: "demo" })).toEqual({
    ok: true,
    root: "/repo",
    change: "demo",
  });
  expect(resolveTaskGraphProps({ root: "/repo" }).ok).toBe(false);
  expect(resolveTaskGraphProps({ change: "demo" }).ok).toBe(false);
  expect(resolveTaskGraphProps({ root: "/repo", change: "../escape" }).ok).toBe(false);
  expect(resolveTaskGraphProps({ root: "/repo", change: "demo\0bad" }, "linux")).toMatchObject({
    ok: false,
    code: "nul_byte",
  });
  expect(resolveTaskGraphProps({ root: "/repo", change: "demo." }, "win32")).toMatchObject({
    ok: false,
    code: "windows_trailing_space_or_dot",
  });
  expect(resolveTaskGraphProps({ root: "/repo", change: "demo " }, "win32")).toMatchObject({
    ok: false,
    code: "windows_trailing_space_or_dot",
  });
  expect(resolveTaskGraphProps({ root: "/repo", change: "demo." }, "linux")).toEqual({
    ok: true,
    root: "/repo",
    change: "demo.",
  });
});

test("compute response validation covers ready, empty, error, and unsupported version", () => {
  expect(
    validateComputeResponseV1({
      apiVersion: 1,
      status: "ready",
      snapshot: {
        change: { id: "demo", title: "Root", revision: "abc" },
        nodes: [{ id: "a" }, { id: "b" }],
        edges: [{ from: "a", to: "b", kind: "dependency", status: "resolved" }],
      },
      layout: {},
      diagnostics: [],
    }).ok,
  ).toBe(true);
  expect(
    validateComputeResponseV1({
      apiVersion: 1,
      status: "empty",
      reason: "no_tasks",
      diagnostics: [],
    }).ok,
  ).toBe(true);
  expect(
    validateComputeResponseV1({
      apiVersion: 1,
      status: "error",
      error: { code: "bad_org", message: "invalid" },
      diagnostics: [],
    }).ok,
  ).toBe(true);
  expect(
    validateComputeResponseV1({
      apiVersion: 2,
      status: "empty",
      reason: "no_tasks",
      diagnostics: [],
    }),
  ).toMatchObject({ ok: false, code: "unsupported_api_version" });
  expect(
    validateComputeResponseV1({
      apiVersion: 1,
      status: "ready",
      snapshot: {
        change: { id: "demo", title: "demo", revision: "abc" },
        nodes: [{ id: "a" }, { id: "b" }],
        edges: [{ from: "a", to: "b", kind: "revisits", status: "resolved" }],
      },
      layout: {},
      diagnostics: [],
    }),
  ).toMatchObject({ ok: false, code: "invalid_edge_kind" });
});

test("criteria normalization, title fallback, and Windows path policy", () => {
  expect(normalizeOrgTaskCriteria("line 1  \r\nline 2\t\r\n")).toBe("line 1\nline 2");
  expect(resolveChangeTitle("chg-1", ["Only root"])).toBe("Only root");
  expect(resolveChangeTitle("chg-1", ["Root 1", "Root 2"])).toBe("chg-1");
  expect(resolveChangeTitle("chg-1", ["   "])).toBe("chg-1");
  expect(validateRelativePath("dir /a.org", "win32")).toMatchObject({
    ok: false,
    code: "windows_trailing_space_or_dot",
  });
  expect(validateRelativePath("dir/a.", "win32")).toMatchObject({
    ok: false,
    code: "windows_trailing_space_or_dot",
  });
  expect(validateRelativePath("dir/a.", "linux").ok).toBe(true);
});

test("pure SHA-256 and criteria normalization match their known bytes", () => {
  expect(revisionSha256("")).toBe("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
  expect(revisionSha256("abc")).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  expect(criteriaDigestSha256("line one  \r\nline two\t\r\n")).toBe(
    criteriaDigestSha256("line one\nline two"),
  );
});

test("computeSnapshot reads a real file and refreshes the dependency after atomic replacement", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-"));
  try {
    const changeDir = join(root, "tspec/changes/demo");
    const tasks = join(changeDir, "tasks.org");
    await mkdirAndWrite(
      tasks,
      "* TODO Task A\n:PROPERTIES:\n:ID: a\n:END:\n** Criteria\n- first\n",
    );
    const first = await computeSnapshot({
      apiVersion: 1,
      changeId: "demo",
      orgText: await readFile(tasks, "utf8"),
      platform: "darwin",
    });
    expect(first.status).toBe("ready");
    if (first.status !== "ready") throw new Error("expected ready");
    expect(first.snapshot.nodes).toHaveLength(1);
    expect(first.snapshot.nodes[0]).toMatchObject({ id: "a", title: "Task A", status: "TODO" });
    expect(first.snapshot.edges).toEqual([]);

    const replacement = join(changeDir, "tasks.next.org");
    await writeFile(
      replacement,
      "* TODO Task A renamed\n:PROPERTIES:\n:ID: a\n:END:\n** Criteria\n- first\n** TODO Task B\n:PROPERTIES:\n:ID: b\n:DEPENDS_ON: a\n:END:\n",
    );
    await rename(replacement, tasks);
    const second = await computeSnapshot({
      apiVersion: 1,
      changeId: "demo",
      orgText: await readFile(tasks, "utf8"),
      platform: "darwin",
    });
    expect(second.status).toBe("ready");
    if (second.status !== "ready") throw new Error("expected ready");
    expect(second.snapshot.change.title).toBe("Task A renamed");
    expect(second.snapshot.nodes.find((node) => node.id === "a")?.title).toBe("Task A renamed");
    expect(second.snapshot.edges).toEqual([
      { from: "a", to: "b", kind: "dependency", status: "resolved" },
    ]);
    expect(second.snapshot.change.revision).not.toBe(first.snapshot.change.revision);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

async function mkdirAndWrite(path: string, contents: string) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, contents);
}

test("computeSnapshot distinguishes empty, invalid, unsupported, multiple roots, and unresolved input", async () => {
  const empty = await computeSnapshot({
    apiVersion: 1,
    changeId: "demo",
    orgText: "* Notes\n** Criteria\n- none\n",
    platform: "linux",
  });
  expect(empty).toEqual({
    apiVersion: 1,
    status: "empty",
    reason: "no_tasks",
    diagnostics: [],
  });

  const unsupported = await computeSnapshot({
    apiVersion: 2,
    changeId: "demo",
    orgText: "* TODO A\n:PROPERTIES:\n:ID: a\n:END:\n",
    platform: "linux",
  });
  expect(unsupported).toMatchObject({ status: "error", error: { code: "unsupported_api_version" } });

  const invalid = await computeSnapshot({
    apiVersion: 1,
    changeId: "demo",
    orgText: "* TODO A\n",
    platform: "linux",
  });
  expect(invalid).toMatchObject({ status: "error", error: { code: "invalid_org" } });

  const multiple = await computeSnapshot({
    apiVersion: 1,
    changeId: "demo",
    orgText:
      "* TODO Root one\n:PROPERTIES:\n:ID: a\n:END:\n* TODO Root two\n:PROPERTIES:\n:ID: b\n:END:\n",
    platform: "linux",
  });
  expect(multiple.status).toBe("ready");
  if (multiple.status !== "ready") throw new Error("expected ready");
  expect(multiple.snapshot.change.title).toBe("demo");

  const unresolved = await computeSnapshot({
    apiVersion: 1,
    changeId: "demo",
    orgText:
      "* TODO Root one\n:PROPERTIES:\n:ID: a\n:END:\n* TODO Root two\n:PROPERTIES:\n:ID: b\n:DEPENDS_ON: ghost\n:END:\n",
    platform: "linux",
  });
  expect(unresolved.status).toBe("ready");
  if (unresolved.status !== "ready") throw new Error("expected ready");
  expect(unresolved.snapshot.edges).toEqual([]);
  expect(unresolved.snapshot.nodes.find((node) => node.id === "b")?.data).toEqual({
    unresolvedDependencies: ["ghost"],
  });
  expect(unresolved.diagnostics).toEqual([
    {
      code: "unresolved_dependency",
      message: "task b depends on missing prerequisite ghost",
      taskId: "b",
      prerequisiteId: "ghost",
    },
  ]);
});

test("computeSnapshot keeps parent ownership separate from dependency edges", async () => {
  const response = await computeSnapshot({
    apiVersion: 1,
    changeId: "demo",
    orgText:
      "* TODO Parent\n:PROPERTIES:\n:ID: parent\n:END:\n** TODO Child\n:PROPERTIES:\n:ID: child\n:END:\n",
    platform: "linux",
  });
  expect(response.status).toBe("ready");
  if (response.status !== "ready") throw new Error("expected ready");
  expect(response.snapshot.nodes.find((node) => node.id === "child")).toMatchObject({
    parentId: "parent",
  });
  expect(response.snapshot.edges).toEqual([]);
});

test("task-graph mod routes valid props to wiki.open and suppresses action on invalid props", async () => {
  const calls: Array<{ name: string; args: unknown }> = [];
  const validView = await loadTaskGraphView({ root: "/repo", change: "demo" }, (name, args) => {
    calls.push({ name, args });
  });
  const tree = validView.render();
  expect(containsText(tree, WIKI_TOOLBAR_GUIDANCE)).toBe(true);
  const button = findById(tree, "task-graph-wiki-open");
  expect(button).toBeDefined();
  button!.calls.on_click[0]();
  expect(calls).toEqual([
    {
      name: "wiki.open",
      args: { cwd: "/repo", change: "demo", source: "workspace_block" },
    },
  ]);

  const invalidCalls: Array<{ name: string; args: unknown }> = [];
  const invalidView = await loadTaskGraphView({ root: "/repo" }, (name, args) => {
    invalidCalls.push({ name, args });
  });
  const invalidTree = invalidView.render();
  expect(findById(invalidTree, "task-graph-wiki-open")).toBeUndefined();
  expect(invalidCalls).toEqual([]);
});

test("palette lists wiki.open entry pointing at the frozen Wiki host", async () => {
  const palette = await readFile(new URL("../defaults/frame/palette/main.js", import.meta.url), "utf8");
  expect(palette).toContain('["wiki.open", { source: "app_menu" }, "Layout", "Open design principles"');
});

test("offline assets pin SpecViz and compute provenance with exact manifest hashes", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-assets-"));
  try {
    const out = join(root, "task-graph");
    const manifest = await buildTaskGraphAssets(out);
    expect(manifest).toMatchObject({
      formatVersion: 1,
      entry: "index.html",
      specViz: {
        name: "spec-viz",
        version: "0.1.0",
        revision: "173f2f4e27f3cd681efddf8d1a4c6d7a0e8f311e",
        license: "MIT",
      },
      compute: {
        source: "defaults/mods/task-graph/contract.js",
        output: "compute.js",
        apiVersion: 1,
        snapshotSchemaVersion: 1,
      },
    });
    expect(manifest.build.lockfile).toBe("bun.lock");
    expect(manifest.build.lockfileSha256).toMatch(/^[0-9a-f]{64}$/);
    expect(manifest.compute.revision).toBe(
      `sha256:${manifest.assets.find((asset: { path: string }) => asset.path === "compute.js").sha256}`,
    );
    expect(manifest.assets.map((asset: { path: string }) => asset.path)).toEqual([
      "LICENSE",
      "THIRD-PARTY-NOTICES-task-graph.txt",
      "compute.js",
      "index.html",
      "viewer.css",
      "viewer.js",
    ]);
    const [html, viewer] = await Promise.all([
      readFile(join(out, "index.html"), "utf8"),
      readFile(join(out, "viewer.js"), "utf8"),
    ]);
    expect(html).toContain('src="./viewer.js"');
    expect(viewer).toContain('from "./compute.js"');
    expect(viewer).toContain("globalThis.torchoTaskGraph");
    expect(viewer).toContain("validateComputeResponseV1");
    expect(viewer).toContain('type: "response"');
    expect(viewer).not.toMatch(/\bfetch\s*\(|\brequire\s*\(|\bnode:|\bprocess\./);
    const bundled = await import(pathToFileURL(join(out, "compute.js")).href);
    expect(bundled.COMPUTE_API_VERSION).toBe(1);
    expect(bundled.SNAPSHOT_SCHEMA_VERSION).toBe(1);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("asset integrity rejects missing, extra, duplicate, escaping, external, and tampered files", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-integrity-"));
  try {
    const base = join(root, "base");
    await buildTaskGraphAssets(base);
    const copy = async (name: string) => {
      const target = join(root, name);
      await cp(base, target, { recursive: true });
      return target;
    };

    const missing = await copy("missing");
    await rm(join(missing, "viewer.js"));
    await expect(verifyTaskGraphAssets(missing)).rejects.toThrow("missing asset: viewer.js");

    const extra = await copy("extra");
    await writeFile(join(extra, "extra.js"), "export const extra = true;\n");
    await expect(verifyTaskGraphAssets(extra)).rejects.toThrow("extra asset is not in the manifest: extra.js");

    const tampered = await copy("tampered");
    const tamperedHtml = await readFile(join(tampered, "index.html"), "utf8");
    await writeFile(join(tampered, "index.html"), tamperedHtml.replace("Torcho task graph", "Torch0 task graph"));
    await expect(verifyTaskGraphAssets(tampered)).rejects.toThrow("hash mismatch for index.html");

    const escaping = await copy("escaping");
    const manifest = JSON.parse(await readFile(join(escaping, "manifest.json"), "utf8"));
    manifest.assets[0].path = "../escape.js";
    await writeFile(join(escaping, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
    await expect(verifyTaskGraphAssets(escaping)).rejects.toThrow("escapes the asset root: ../escape.js");

    const duplicate = await copy("duplicate");
    const duplicateManifest = JSON.parse(await readFile(join(duplicate, "manifest.json"), "utf8"));
    duplicateManifest.assets[1].path = duplicateManifest.assets[0].path;
    await writeFile(join(duplicate, "manifest.json"), `${JSON.stringify(duplicateManifest, null, 2)}\n`);
    await expect(verifyTaskGraphAssets(duplicate)).rejects.toThrow("duplicate asset");

    const source = join(root, "external-source");
    await cp(join(repoRoot, "assets/task-graph"), source, { recursive: true });
    await writeFile(
      join(source, "viewer.js"),
      `${await readFile(join(source, "viewer.js"), "utf8")}\nfetch("https://example.com/task-graph.js");\n`,
    );
    await expect(
      buildTaskGraphAssets(join(root, "external"), { sourceDir: source }),
    ).rejects.toThrow("viewer.js contains external URL");
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("package verification rejects runtime binaries and runs before signing", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-package-"));
  try {
    const packageDir = join(root, "Torcho.app");
    const assetDir = join(packageDir, "Contents/Resources/task-graph");
    await mkdir(dirname(assetDir), { recursive: true });
    await buildTaskGraphAssets(assetDir);
    await mkdir(join(packageDir, "Contents/MacOS"), { recursive: true });
    await writeFile(join(packageDir, "Contents/MacOS/node"), "");
    await expect(verifyTaskGraphPackage(packageDir, assetDir)).rejects.toThrow(
      "package contains a Node or Bun runtime binary",
    );

    const packageScript = await readFile(new URL("../scripts/package", import.meta.url), "utf8");
    const buildCall = packageScript.indexOf('pack_task_graph "$app" "$app/Contents/Resources/task-graph"');
    const signCall = packageScript.indexOf('scripts/mac-sign "$app"');
    const postSignVerify = packageScript.indexOf(
      '"$asset_runtime" scripts/task-graph-assets.mjs verify-package "$app" "$app/Contents/Resources/task-graph"',
      signCall,
    );
    expect(buildCall).toBeGreaterThan(0);
    expect(buildCall).toBeLessThan(signCall);
    expect(signCall).toBeLessThan(postSignVerify);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("task-graph mod ignores decisions.yaml watch changes and marks refresh errors stale", async () => {
  const source = await readFile(new URL("../defaults/mods/task-graph/main.js", import.meta.url), "utf8");
  const body = source
    .replace(/^import .*;\n/gm, "")
    .replace("export default class TaskGraph", "class TaskGraph");
  const element = () => new MockElement();
  const TaskGraph = new Function(
    "View",
    "div",
    "v_flex",
    "h_flex",
    "props",
    "run",
    "theme",
    "window",
    "WIKI_TOOLBAR_GUIDANCE",
    "resolveTaskGraphProps",
    `${body}\nreturn { TaskGraph, hasRelevantWatchChange };`,
  )(
    class {},
    element,
    element,
    element,
    () => ({ root: "/repo", change: "demo" }),
    () => {},
    () => ({
      background: "#000",
      surface: "#111",
      border: "#222",
      foreground: "#fff",
      muted: "#aaa",
      dim: "#888",
      blocked: "#f55",
    }),
    () => ({ platform: "macos" }),
    WIKI_TOOLBAR_GUIDANCE,
    resolveTaskGraphProps,
  );
  expect(TaskGraph.hasRelevantWatchChange(["/repo/tspec/changes/demo/decisions.yaml"])).toBe(false);
  expect(TaskGraph.hasRelevantWatchChange(["/repo/tspec/changes/demo/tasks.org"])).toBe(true);
  expect(
    TaskGraph.hasRelevantWatchChange([
      "/repo/tspec/changes/demo/decisions.yaml",
      "/repo/tspec/changes/demo/tasks.org",
    ]),
  ).toBe(true);

  const view = new TaskGraph.TaskGraph();
  view.response = {
    apiVersion: 1,
    status: "ready",
    snapshot: {
      change: { id: "demo", title: "Demo", revision: "rev1" },
      nodes: [],
      edges: [],
    },
    layout: {},
    diagnostics: [],
  };
  view.phase = "error";
  view.error = { code: "read_failed", message: "disk removed" };
  expect(view.phaseLabel()).toBe("stale");
  const rendered = view.render();
  expect(containsText(rendered, "Previous snapshot is stale.")).toBe(true);
  expect(containsText(rendered, "read_failed")).toBe(true);
});

test("viewer bridge v1 enforces envelope identity, generation order, and response shape", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-viewer-"));
  const previousDocument = (globalThis as any).document;
  const previousWebkit = (globalThis as any).webkit;
  const previousBridge = (globalThis as any).torchoTaskGraph;
  try {
    const out = join(root, "assets");
    await buildTaskGraphAssets(out);
    const makeNode = (tag = "div") => ({
      tag,
      className: "",
      textContent: "",
      dataset: {} as Record<string, string>,
      children: [] as any[],
      append(...items: any[]) {
        this.children.push(...items);
      },
      replaceChildren(...items: any[]) {
        this.children = [...items];
      },
    });
    const nodes = new Map<string, ReturnType<typeof makeNode>>([
      ["#task-graph", makeNode("main")],
      ["#title", makeNode("h1")],
      ["#status", makeNode("p")],
      ["#tasks", makeNode("ul")],
      ["#dependencies", makeNode("ul")],
      ["#diagnostics", makeNode("ul")],
    ]);
    const posted: any[] = [];
    (globalThis as any).document = {
      querySelector: (selector: string) => nodes.get(selector) ?? null,
      createElement: (tag: string) => makeNode(tag),
    };
    (globalThis as any).webkit = {
      messageHandlers: {
        taskGraph: {
          postMessage: (message: unknown) => posted.push(message),
        },
      },
    };
    const viewer = await import(`${pathToFileURL(join(out, "viewer.js")).href}?t=${Date.now()}`);
    expect(posted).toEqual([{ version: 1, type: "ready" }]);

    const badVersion = await viewer.receive({
      version: 2,
      type: "compute",
      blockId: "p1",
      incarnation: 1,
      generation: 1,
      request: { apiVersion: 1, changeId: "demo", orgText: "", platform: "darwin" },
    });
    expect(badVersion).toEqual({ accepted: false, reason: "unsupported_bridge_version" });

    const first = await viewer.receive({
      version: 1,
      type: "compute",
      blockId: "p1",
      incarnation: 1,
      generation: 1,
      request: {
        apiVersion: 1,
        changeId: "demo",
        orgText: "* TODO Parent\n:PROPERTIES:\n:ID: p\n:END:\n** TODO Child\n:PROPERTIES:\n:ID: c\n:END:\n",
        platform: "darwin",
      },
    });
    expect(first.accepted).toBe(true);
    expect(posted).toHaveLength(2);
    expect(posted[1]).toMatchObject({
      version: 1,
      type: "response",
      blockId: "p1",
      incarnation: 1,
      generation: 1,
      response: { status: "ready", apiVersion: 1 },
    });
    expect(nodes.get("#tasks")!.children[1].children[2].textContent).toBe("c · parent p");

    const foreign = await viewer.receive({
      version: 1,
      type: "compute",
      blockId: "p2",
      incarnation: 1,
      generation: 2,
      request: { apiVersion: 1, changeId: "demo", orgText: "", platform: "darwin" },
    });
    expect(foreign).toEqual({ accepted: false, reason: "foreign_block" });

    const stale = await viewer.receive({
      version: 1,
      type: "compute",
      blockId: "p1",
      incarnation: 1,
      generation: 1,
      request: { apiVersion: 1, changeId: "demo", orgText: "", platform: "darwin" },
    });
    expect(stale).toEqual({ accepted: false, reason: "stale_generation" });
    expect(posted).toHaveLength(2);
  } finally {
    (globalThis as any).document = previousDocument;
    (globalThis as any).webkit = previousWebkit;
    (globalThis as any).torchoTaskGraph = previousBridge;
    await rm(root, { recursive: true, force: true });
  }
});

test("asset builder rejects importScripts and navigator.sendBeacon", async () => {
  const root = await mkdtemp(join(tmpdir(), "torcho-task-graph-netapi-"));
  try {
    const source = join(root, "source");
    await cp(join(repoRoot, "assets/task-graph"), source, { recursive: true });
    const base = await readFile(join(source, "viewer.js"), "utf8");
    await writeFile(join(source, "viewer.js"), `${base}\nnavigator.sendBeacon("/x");\n`);
    await expect(buildTaskGraphAssets(join(root, "out-beacon"), { sourceDir: source })).rejects.toThrow(
      "network API",
    );
    await writeFile(join(source, "viewer.js"), `${base}\nimportScripts("./extra.js");\n`);
    await expect(buildTaskGraphAssets(join(root, "out-import"), { sourceDir: source })).rejects.toThrow(
      "network API",
    );
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
