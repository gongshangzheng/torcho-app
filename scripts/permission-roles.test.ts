import { expect, test } from "bun:test";
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const moduleSource = (await readFile(
  new URL("../defaults/mods/sheet-side-roles/permission-roles.js", import.meta.url),
  "utf8",
)).replace(/^export /gm, "");
const {
  PERMISSION_ROLE_LABEL,
  UNSET_ROLE_TEXT,
  permissionRoleBadge,
  loadPermissionRoles,
  roleSwitchRequest,
  classifyRoleSwitchResponse,
  switchPermissionRole,
} = new Function(`${moduleSource}; return {
  PERMISSION_ROLE_LABEL, UNSET_ROLE_TEXT, permissionRoleBadge, loadPermissionRoles,
  roleSwitchRequest, classifyRoleSwitchResponse, switchPermissionRole,
};`)();

type RunOptions = { on: string | null; timeout: number };
type ProcessResult = { code: number; stdout: string; stderr: string };

function spawnTorcho(binDir: string, root: string, env: Record<string, string>) {
  return async (command: string, args: string[], _options: RunOptions): Promise<ProcessResult> => {
    const proc = Bun.spawn([command, ...args], {
      env: {
        PATH: `${binDir}:/usr/bin:/bin`,
        ARGV_FILE: join(root, "argv"),
        RESPONSE_FILE: join(root, "response.json"),
        RESPONSE_CODE: "0",
        RESPONSE_STDERR: "",
        ...env,
      },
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
}

async function withTorchoFixture<T>(body: (env: {
  root: string;
  argvFile: string;
  setResponse: (payload: unknown, code?: number, stderr?: string) => Promise<Record<string, string>>;
}) => Promise<T>): Promise<T> {
  const root = await mkdtemp(join(tmpdir(), "torcho-permission-roles-"));
  const binDir = join(root, "bin");
  await mkdir(binDir, { recursive: true });
  const script = join(binDir, "torcho");
  await writeFile(script, `#!/bin/sh
printf '%s\\n' "$@" > "$ARGV_FILE"
if [ -s "$RESPONSE_FILE" ]; then cat "$RESPONSE_FILE"; fi
if [ -n "$RESPONSE_STDERR" ]; then printf '%s' "$RESPONSE_STDERR" >&2; fi
exit "$RESPONSE_CODE"
`);
  await chmod(script, 0o755);
  const setResponse = async (payload: unknown, code = 0, stderr = "") => {
    await writeFile(join(root, "response.json"), typeof payload === "string" ? payload : JSON.stringify(payload));
    return { RESPONSE_CODE: String(code), RESPONSE_STDERR: stderr };
  };
  try {
    return await body({ root, argvFile: join(root, "argv"), setResponse });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

test("badge reads only torcho.permission_role and never infers from work_role or permission", () => {
  expect(PERMISSION_ROLE_LABEL).toBe("torcho.permission_role");
  expect(permissionRoleBadge({
    "torcho.permission_role": "DocReviewer",
    "torcho.role": "reviewer",
    "torcho.perm": "worker",
  })).toEqual({ roleName: "DocReviewer", isSet: true, text: "DocReviewer" });
  for (const labels of [
    {},
    { "torcho.role": "planner", "torcho.perm": "planner" },
    { "torcho.permission_role": "   ", "torcho.role": "planner" },
    { "torcho.permission_role": 42, "torcho.perm": "worker" },
  ]) {
    expect(permissionRoleBadge(labels)).toEqual({ roleName: null, isSet: false, text: UNSET_ROLE_TEXT });
    expect(UNSET_ROLE_TEXT).toBe("未设置");
  }
});

test("module source handles no coordinator credentials, grant ids, or role-switch CLI", () => {
  for (const forbidden of ["coordinator.token", "parent_grant_id", "new_grant_id", "actor", "scope"]) {
    expect(moduleSource).not.toContain(forbidden);
  }
  expect(moduleSource).not.toMatch(/["']role["']\s*,\s*["']switch/);
  expect(moduleSource).not.toContain("authority.role_switch_managed");
});

test("role catalog runs real torcho role catalog --json with core catalog names", async () => {
  await withTorchoFixture(async ({ root, argvFile, setResponse }) => {
    const env = await setResponse({
      checkout: "/repo/checkout",
      roles: [
        { name: "Architect", source: "builtin", preset: "Architect", content_digest: "d1", rules: {} },
        { name: "DocReviewer", source: "user_roles_json", preset: null, content_digest: "d2", rules: { "code:read": "allow" } },
      ],
    });
    const run = await spawnTorcho(join(root, "bin"), root, env);
    const result = await loadPermissionRoles({ run, checkout: "/repo/checkout" });
    expect(result.ok).toBe(true);
    expect(result.roles.map((r: { name: string }) => r.name)).toEqual(["Architect", "DocReviewer"]);
    expect((await readFile(argvFile, "utf8")).trim().split("\n")).toEqual([
      "role", "catalog", "--json", "--checkout", "/repo/checkout",
    ]);
  });
});

test("role catalog surfaces core JSON errors, legacy usage errors, and malformed output", async () => {
  await withTorchoFixture(async ({ root, setResponse }) => {
    let env = await setResponse("", 1, JSON.stringify({
      error: { kind: "invalid_role_profile", message: "unknown base preset", hint: "check roles.json" },
    }));
    const run = (e: Record<string, string>) => (c: string, a: string[], o: RunOptions) =>
      spawnTorcho(join(root, "bin"), root, e)(c, a, o);
    const profileError = await loadPermissionRoles({ run: run(env) });
    expect(profileError.ok).toBe(false);
    expect(profileError.error.kind).toBe("invalid_role_profile");
    expect(profileError.error.hint).toBe("check roles.json");
    expect(profileError.notice.level).toBe("error");

    env = await setResponse("", 2, "error: unrecognized subcommand 'role'");
    const legacy = await loadPermissionRoles({ run: run(env) });
    expect(legacy.ok).toBe(false);
    expect(legacy.error.kind).toBe("usage_error");
    expect(legacy.error.message).toContain("unrecognized subcommand");

    for (const bad of [
      "not json",
      JSON.stringify({ roles: [{ name: "Architect" }, { name: "Architect" }] }),
      JSON.stringify({ roles: [{ name: "   " }] }),
      JSON.stringify({}),
    ]) {
      env = await setResponse(bad);
      const failed = await loadPermissionRoles({ run: run(env) });
      expect(failed.ok).toBe(false);
      expect(failed.error.kind).toBe("invalid_output");
    }
  });
});

test("missing torcho binary reports an unavailable failure rather than throwing", async () => {
  const realRun = async (command: string, args: string[]) => {
    const proc = Bun.spawn([command, ...args], { env: { PATH: "/nonexistent-fixture-bin" }, stdout: "pipe", stderr: "pipe" });
    const [stdout, stderr, code] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
      proc.exited,
    ]);
    return { code, stdout, stderr };
  };
  const catalog = await loadPermissionRoles({ run: realRun });
  expect(catalog.ok).toBe(false);
  expect(catalog.error.kind).toBe("unavailable");
});

test("roleSwitchRequest passes only target and role_name to the host bridge", () => {
  expect(roleSwitchRequest({ terminal: "remote/t7", roleName: "Verifier" })).toEqual({
    target: { terminal: "remote/t7" }, role_name: "Verifier",
  });
  expect(roleSwitchRequest({ agent: "run-42", roleName: "DocReviewer" })).toEqual({
    target: { agent: "run-42" }, role_name: "DocReviewer",
  });
  expect(() => roleSwitchRequest({ terminal: "t1", agent: "a", roleName: "Verifier" })).toThrow();
  expect(() => roleSwitchRequest({ roleName: "Verifier" })).toThrow();
  expect(() => roleSwitchRequest({ terminal: "t1", roleName: " " })).toThrow();
});

test("switchPermissionRole sends no credentials or grant ids and separates switch outcomes", async () => {
  const calls: unknown[] = [];
  const notices: { title: string; level: string }[] = [];
  const bridgeResponses: unknown[] = [];
  const bridge = async (payload: unknown) => {
    calls.push(payload);
    return bridgeResponses.shift();
  };

  const okPayload = {
    ok: true,
    role_name: "DocReviewer",
    work_role: "reviewer",
    new_grant_id: "g-new",
    notification_delivered: true,
    notification_error: null,
    labels: { "torcho.permission_role": "DocReviewer", "torcho.role": "reviewer" },
    message: "Role switched to DocReviewer.",
  };
  bridgeResponses.push(okPayload);
  const ok = await switchPermissionRole({
    bridge, target: { terminal: "t7" }, roleName: "DocReviewer", notifyUser: n => notices.push(n),
  });
  expect(ok.status).toBe("switched");
  expect(ok.roleName).toBe("DocReviewer");
  expect(ok.labels["torcho.permission_role"]).toBe("DocReviewer");
  expect((ok as { newGrantId?: unknown }).newGrantId).toBeUndefined();
  expect(notices[0].level).toBe("success");
  expect(calls[0]).toEqual({ target: { terminal: "t7" }, role_name: "DocReviewer" });

  bridgeResponses.push({
    ...okPayload,
    notification_delivered: false,
    notification_error: "target subagent run-1 has no live terminal",
  });
  const undelivered = await switchPermissionRole({ bridge, target: { agent: "run-1" }, roleName: "DocReviewer" });
  expect(undelivered.status).toBe("switched_delivery_failed");
  expect(undelivered.delivered).toBe(false);
  expect(undelivered.deliveryError).toBe("target subagent run-1 has no live terminal");
  expect(undelivered.notice.level).toBe("warning");

  for (const [kind, title] of [
    ["permission_denied", "Role switch not permitted"],
    ["role_denied", "Role switch not permitted"],
    ["ambiguous_target_grant", "Role switch refused: ambiguous grants"],
  ]) {
    bridgeResponses.push({
      ok: false,
      error: { kind, message: "switch refused by authority", hint: "inspect grants" },
    });
    const failed = await switchPermissionRole({
      bridge, target: { terminal: "t7" }, roleName: "Architect", notifyUser: n => notices.push(n),
    });
    expect(failed.status).toBe("failed");
    expect(failed.error.kind).toBe(kind);
    expect((failed as { labels?: unknown }).labels).toBeUndefined();
    expect(notices.at(-1)).toMatchObject({ title, level: "error" });
  }
});

test("needs_authority pauses as pending_authority without retry or optimistic labels", async () => {
  const calls: unknown[] = [];
  const bridge = async (payload: unknown) => {
    calls.push(payload);
    return {
      ok: false,
      error: { kind: "needs_authority", message: "owner approval required", hint: "", wait_owner: "planner" },
    };
  };
  const outcome = await switchPermissionRole({
    bridge, target: { agent: "run-7" }, roleName: "DocReviewer", notifyUser: () => {},
  });
  expect(outcome.status).toBe("pending_authority");
  expect(outcome.waitOwner).toBe("planner");
  expect((outcome as { labels?: unknown }).labels).toBeUndefined();
  expect((outcome as { roleName?: unknown }).roleName).toBeUndefined();
  expect(outcome.notice.level).toBe("warning");
  expect(outcome.notice.title).toBe("Role switch needs approval");
  expect(outcome.notice.body).toContain("owner approval required");
  expect(outcome.notice.body).toContain("Waiting for planner to approve.");
  expect(calls).toEqual([{ target: { agent: "run-7" }, role_name: "DocReviewer" }]);

  expect(classifyRoleSwitchResponse({
    kind: "needs_authority", message: "approve this switch", waitOwner: "owner-2",
  })).toMatchObject({ status: "pending_authority", waitOwner: "owner-2" });
  expect(
    classifyRoleSwitchResponse({ error: { kind: "needs_authority", message: "approve", hint: "" } }).notice.body,
  ).toContain("Waiting for authority approval.");
});

test("bridge rejections and malformed responses never report fake success", async () => {
  const rejecting = await switchPermissionRole({
    bridge: async () => { throw new Error("host bridge pipe closed"); },
    target: { terminal: "t1" },
    roleName: "Executor",
  });
  expect(rejecting.status).toBe("failed");
  expect(rejecting.error.kind).toBe("bridge_unavailable");

  for (const bad of [
    null,
    {},
    { ok: true, role_name: "Verifier", notification_delivered: true },
    { ok: true, role_name: "Verifier", notification_delivered: "yes", labels: {} },
  ]) {
    const outcome = await switchPermissionRole({ bridge: async () => bad, target: { terminal: "t1" }, roleName: "Executor" });
    expect(outcome.status).toBe("failed");
    expect(outcome.error.kind).toBe("unconfirmed_output");
  }
  expect(classifyRoleSwitchResponse({ role_name: "Verifier", notification_delivered: true, labels: {} })).toMatchObject({ status: "switched", roleName: "Verifier" });
  expect(classifyRoleSwitchResponse({ error: { kind: "ambiguous_target_grant", message: "two grants", hint: "" } })).toMatchObject({ status: "failed", error: { kind: "ambiguous_target_grant" } });
});
