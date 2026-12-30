import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";
import {
  BRIDGE_PROTOCOL_VERSION,
  COMPUTE_API_VERSION,
  isV1InputFile,
  normalizeOrgTaskCriteria,
  resolveChangeTitle,
  resolveTaskGraphProps,
  validateComputeResponseV1,
  validateRelativePath,
} from "../defaults/mods/task-graph/contract.js";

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
