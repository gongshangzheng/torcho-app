import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";
import {
  applyGraphResult,
  authorizeCrossWorktreeNavigation,
  dispatchSessionPageEvent,
  openSessionPage,
  openSessionPageFromViewer,
  openTargetScopePage,
  openViewerSlot,
  rejectLegacyOverlayCommand,
  researchOpenRequest,
  returnToSessionRoot,
  returnToViewer,
  selectBreadcrumb,
  selectNode,
  sessionEventForNodeGraphAction,
  setZoom,
  switchViewRoot,
  toggleCollapsed,
  TORCHO_VIEWER_OPEN_COMMAND,
  TORCHO_VIEWER_RETURN_COMMAND,
  validateNodeGraphSnapshot,
  validateResearchReference,
} from "../defaults/mods/session-execution/contract.js";

type NodeOptions = {
  parent?: string;
  worktree?: string | null;
  command?: unknown;
  title?: string;
  state?: string;
};

function commandResult() {
  return {
    ended: true,
    termination_reason: "failed",
    exit_code: 7,
    duration_ms: 12,
    output_summary: "failed command",
    failure_reason: null,
    stdout_summary: null,
    stderr_summary: null,
    stdout_truncated: null,
    stderr_truncated: null,
    env_keys: [],
  };
}

function node(uuid: string, kind: string, options: NodeOptions = {}) {
  return {
    node_uuid: uuid,
    handle: uuid,
    node_kind: kind,
    title: options.title ?? uuid,
    summary: `${uuid} summary`,
    state: options.state ?? "ready",
    attempt: 1,
    revision: 1,
    worktree_uuid:
      options.worktree === undefined ? "wt-a" : options.worktree,
    parent_node_uuids: options.parent ? [options.parent] : [],
    agent_uuid: null,
    agent_parent_uuid: null,
    command: options.command ?? null,
  };
}

function edge(edgeUuid: string, kind: string, from: string, to: string) {
  return {
    edge_uuid: edgeUuid,
    kind,
    from_node_uuid: from,
    to_node_uuid: to,
    created_ms: 1,
    origin: "core",
  };
}

function sampleRaw() {
  return {
    root_node_uuids: ["r"],
    selected_node_uuid: null,
    nodes: [
      node("r", "prompt", { title: "Session root", worktree: "wt-a" }),
      node("c0", "command", {
        parent: "r",
        title: "Original command",
        worktree: "wt-a",
        command: commandResult(),
        state: "failed",
      }),
      node("c1", "command", {
        parent: "r",
        title: "Retry command",
        worktree: "wt-a",
        state: "active",
      }),
      node("c2", "task", {
        parent: "r",
        title: "Task node",
        worktree: null,
        state: "waiting",
      }),
    ],
    edges: [
      edge("e-spawn-c0", "spawned", "r", "c0"),
      edge("e-spawn-c1", "spawned", "r", "c1"),
      edge("e-spawn-c2", "spawned", "r", "c2"),
      edge("e-retry", "retry_of", "c1", "c0"),
      edge("e-handoff", "handed_off_to", "c0", "c1"),
      edge("e-depends", "depends_on", "c2", "c0"),
      edge("e-hidden", "verifies", "c2", "ghost"),
    ],
    omitted_edge_count: 2,
  };
}

function chainRaw() {
  return {
    root_node_uuids: ["r"],
    selected_node_uuid: null,
    nodes: [
      node("r", "prompt", { title: "Root", worktree: "wt-a" }),
      node("c1", "task", { parent: "r", title: "Child", worktree: "wt-a" }),
      node("c2", "task", {
        parent: "c1",
        title: "Grandchild",
        worktree: "wt-a",
      }),
    ],
    edges: [
      edge("e1", "spawned", "r", "c1"),
      edge("e2", "spawned", "c1", "c2"),
    ],
    omitted_edge_count: 0,
  };
}

function graphWithoutC2() {
  return {
    root_node_uuids: ["r"],
    selected_node_uuid: null,
    nodes: [
      node("r", "prompt", { title: "Root", worktree: "wt-a" }),
      node("c1", "task", { parent: "r", title: "Child", worktree: "wt-a" }),
    ],
    edges: [edge("e1", "spawned", "r", "c1")],
    omitted_edge_count: 0,
  };
}

function identity(pageId = "page-1", rootNodeUuid = "r") {
  return {
    pageId,
    sessionId: "session-1",
    rootNodeUuid,
    worktreeScope: "wt-a",
  };
}

test("session page opens at root, maps Core fields, and keeps command-only results", () => {
  const opened = openSessionPage(identity());
  expect(opened.ok).toBe(true);
  expect(opened.page.state).toBe("loading");
  expect(opened.page.generation).toBe(1);

  const applied = applyGraphResult(opened.page, 1, sampleRaw());
  expect(applied.ok).toBe(true);
  expect(applied.page.state).toBe("ready");
  const model = applied.page.snapshot.model;
  expect(model.sessionRootNodeUuid).toBe("r");
  expect(model.viewRootNodeUuid).toBe("r");
  expect(model.worktreeScope).toBe("wt-a");
  expect(model.breadcrumb).toEqual([{ nodeUuid: "r", title: "Session root" }]);
  expect(model.hiddenCrossEdgeCount).toBe(1);
  expect(model.coreOmittedEdgeCount).toBe(2);
  expect(model.totalHiddenEdgeCount).toBe(3);
  expect(model.nodes.map((entry: any) => entry.nodeUuid)).not.toContain("ghost");

  const command = model.nodes.find((entry: any) => entry.nodeUuid === "c0");
  expect(command.commandResult.termination_reason).toBe("failed");
  expect(command.commandResult.exit_code).toBe(7);
  expect(command.worktreeUuid).toBe("wt-a");
  expect(command.worktreeScopeKnown).toBe(true);

  const task = model.nodes.find((entry: any) => entry.nodeUuid === "c2");
  expect(task.commandResult).toBeNull();
  expect(task.worktreeUuid).toBeNull();
  expect(task.worktreeScopeKnown).toBe(false);

  expect(model.edges.find((entry: any) => entry.kind === "retry_of")).toMatchObject({
    fromNodeUuid: "c1",
    toNodeUuid: "c0",
    direction: "retry_to_original",
    mainTree: false,
  });
  expect(model.edges.find((entry: any) => entry.kind === "depends_on")).toMatchObject({
    fromNodeUuid: "c2",
    toNodeUuid: "c0",
    direction: "dependent_to_prerequisite",
  });
  expect(model.edges.find((entry: any) => entry.kind === "spawned")).toMatchObject({
    direction: "creator_to_created",
    mainTree: true,
  });

  const invalid = sampleRaw();
  invalid.nodes[3].command = commandResult();
  expect(validateNodeGraphSnapshot(invalid, {})).toMatchObject({
    ok: false,
    code: "unexpected_result_view",
  });
  const invalidKind = sampleRaw();
  invalidKind.nodes[0].node_kind = "unknown";
  expect(validateNodeGraphSnapshot(invalidKind, {})).toMatchObject({
    ok: false,
    code: "unsupported_node_kind",
  });
  const invalidState = sampleRaw();
  invalidState.nodes[0].state = "unknown";
  expect(validateNodeGraphSnapshot(invalidState, {})).toMatchObject({
    ok: false,
    code: "unsupported_node_state",
  });
  const missingOmitted = sampleRaw();
  delete (missingOmitted as any).omitted_edge_count;
  expect(validateNodeGraphSnapshot(missingOmitted, {})).toMatchObject({
    ok: false,
    code: "invalid_response",
  });
});

test("breadcrumb switching preserves the Session root and fails closed", () => {
  const opened = openSessionPage(identity());
  const ready = applyGraphResult(opened.page, 1, chainRaw()).page;

  const switched = switchViewRoot(ready, "c2");
  expect(switched.ok).toBe(true);
  expect(switched.page.state).toBe("refreshing");
  expect(switched.page.generation).toBe(2);
  expect(switched.page.view.sessionRootNodeUuid).toBe("r");
  expect(switched.page.view.viewRootNodeUuid).toBe("c2");
  expect(switched.page.snapshot).not.toBeNull();

  const refreshed = applyGraphResult(switched.page, 2, chainRaw()).page;
  expect(refreshed.state).toBe("ready");
  expect(refreshed.snapshot.model.breadcrumb.map((entry: any) => entry.nodeUuid)).toEqual([
    "r",
    "c1",
    "c2",
  ]);

  const up = selectBreadcrumb(refreshed, "c1");
  expect(up.ok).toBe(true);
  expect(up.page.generation).toBe(3);
  const afterUp = applyGraphResult(up.page, 3, chainRaw()).page;
  expect(afterUp.snapshot.model.breadcrumb.map((entry: any) => entry.nodeUuid)).toEqual([
    "r",
    "c1",
  ]);

  const home = returnToSessionRoot(afterUp);
  expect(home.ok).toBe(true);
  expect(home.page.generation).toBe(4);
  const afterHome = applyGraphResult(home.page, 4, chainRaw()).page;
  expect(afterHome.view.viewRootNodeUuid).toBe("r");
  expect(afterHome.view.focusNodeUuid).toBeNull();

  const beforeMissing = afterHome;
  const missing = switchViewRoot(afterHome, "missing");
  expect(missing).toMatchObject({ ok: false, code: "missing_view_root" });
  expect(beforeMissing.view.viewRootNodeUuid).toBe("r");

  const toC2 = switchViewRoot(afterHome, "c2");
  const readyC2 = applyGraphResult(toC2.page, 5, chainRaw()).page;
  const toC2Again = switchViewRoot(readyC2, "c2");
  expect(toC2Again.ok).toBe(true);
  expect(toC2Again.page.generation).toBe(6);
  const failedRefresh = applyGraphResult(toC2Again.page, 6, graphWithoutC2());
  expect(failedRefresh.ok).toBe(true);
  expect(failedRefresh.page.state).toBe("stale");
  expect(failedRefresh.page.error).toMatchObject({ code: "missing_view_root" });
  expect(failedRefresh.page.snapshot).not.toBeNull();
});

test("session page FSM covers stale, error, refresh, and late replies", () => {
  const opened = openSessionPage(identity());
  const ready = applyGraphResult(opened.page, 1, sampleRaw()).page;
  const snapshot = ready.snapshot;

  expect(
    dispatchSessionPageEvent(opened.page, {
      type: "snapshot_ok",
      generation: 0,
      snapshot,
    }),
  ).toMatchObject({ ok: false, code: "stale_generation" });

  const loadingReady = dispatchSessionPageEvent(opened.page, {
    type: "snapshot_ok",
    generation: 1,
    snapshot,
  });
  expect(loadingReady.ok).toBe(true);
  expect(loadingReady.effect.type).toBe("render_core_snapshot");
  expect(loadingReady.page.state).toBe("ready");

  const refreshing = dispatchSessionPageEvent(loadingReady.page, {
    type: "scope_or_graph_changed",
  });
  expect(refreshing.effect).toEqual({ type: "start_new_generation", generation: 2 });

  expect(
    dispatchSessionPageEvent(refreshing.page, {
      type: "load_failed",
      generation: 1,
      error: { code: "connection_lost", message: "lost" },
    }),
  ).toMatchObject({ ok: false, code: "stale_generation" });

  const superseded = dispatchSessionPageEvent(refreshing.page, {
    type: "scope_or_graph_changed",
  });
  expect(superseded.effect).toEqual({ type: "supersede_generation", generation: 3 });

  const stale = dispatchSessionPageEvent(superseded.page, {
    type: "load_failed",
    generation: 3,
    error: { code: "connection_lost", message: "lost" },
  });
  expect(stale.ok).toBe(true);
  expect(stale.page.state).toBe("stale");
  expect(stale.effect.type).toBe("mark_stale_and_report");
  expect(stale.page.snapshot).not.toBeNull();

  expect(
    dispatchSessionPageEvent(stale.page, {
      type: "snapshot_ok",
      generation: 3,
      snapshot,
    }),
  ).toMatchObject({ ok: false, code: "invalid_transition" });

  const reconnect = dispatchSessionPageEvent(stale.page, {
    type: "reload_or_reconnect",
  });
  expect(reconnect.effect).toEqual({ type: "start_new_generation", generation: 4 });
  const reconnected = dispatchSessionPageEvent(reconnect.page, {
    type: "snapshot_ok",
    generation: 4,
    snapshot,
  });
  expect(reconnected.page.state).toBe("ready");
  expect(reconnected.effect.type).toBe("replace_snapshot");

  const lost = dispatchSessionPageEvent(reconnected.page, { type: "connection_lost" });
  expect(lost.page.state).toBe("stale");
  expect(lost.effect.type).toBe("mark_stale_and_keep_snapshot");
  expect(lost.page.snapshot).not.toBeNull();

  const reloaded = dispatchSessionPageEvent(lost.page, { type: "reload_or_reconnect" });
  const back = dispatchSessionPageEvent(reloaded.page, {
    type: "snapshot_ok",
    generation: 5,
    snapshot,
  });
  const withoutSnapshot = { ...back.page, snapshot: null };
  const noSnapshot = dispatchSessionPageEvent(withoutSnapshot, {
    type: "connection_lost",
  });
  expect(noSnapshot.page.state).toBe("error");
  expect(noSnapshot.effect.type).toBe("clear_and_report_connection_error");
  expect(noSnapshot.page.error.code).toBe("connection_lost");

  expect(
    dispatchSessionPageEvent(noSnapshot.page, {
      type: "snapshot_ok",
      generation: 5,
      snapshot,
    }),
  ).toMatchObject({ ok: false, code: "invalid_transition" });

  const retry = dispatchSessionPageEvent(noSnapshot.page, { type: "retry_requested" });
  expect(retry.effect).toEqual({ type: "start_new_generation", generation: 6 });
  const retryFailed = dispatchSessionPageEvent(retry.page, {
    type: "load_failed",
    generation: 6,
    error: { code: "connection_lost", message: "lost" },
  });
  expect(retryFailed.page.state).toBe("error");
  expect(retryFailed.effect.type).toBe("clear_and_report");

  const retryAgain = dispatchSessionPageEvent(retryFailed.page, { type: "retry_requested" });
  const readyAgain = dispatchSessionPageEvent(retryAgain.page, {
    type: "snapshot_ok",
    generation: 7,
    snapshot,
  });
  expect(readyAgain.page.state).toBe("ready");

  const closed = dispatchSessionPageEvent(readyAgain.page, { type: "close_page" });
  expect(closed.page.state).toBe("closed");
  expect(closed.effect.type).toBe("dispose_subscriptions");
  expect(
    dispatchSessionPageEvent(closed.page, { type: "close_page" }),
  ).toMatchObject({ ok: false, code: "invalid_transition" });
  const disposed = dispatchSessionPageEvent(closed.page, { type: "dispose" });
  expect(disposed.effect.type).toBe("finish");
  expect(disposed.page.disposed).toBe(true);
  expect(
    dispatchSessionPageEvent(disposed.page, { type: "dispose" }),
  ).toMatchObject({ ok: false, code: "already_disposed" });
});

test("view state is isolated between pages and rejects invalid controls", () => {
  const openedA = openSessionPage(identity("page-a"));
  const openedB = openSessionPage(identity("page-b"));
  const pageA = applyGraphResult(openedA.page, 1, sampleRaw()).page;
  const pageB = applyGraphResult(openedB.page, 1, sampleRaw()).page;

  const collapsed = toggleCollapsed(pageA, "c1");
  const zoomed = setZoom(collapsed.page, 2.5);
  const selected = selectNode(zoomed.page, "c2");
  expect(selected.page.viewState).toEqual({
    collapsedNodeUuids: ["c1"],
    zoom: 2.5,
    selectedNodeUuid: "c2",
  });
  expect(pageB.viewState).toEqual({
    collapsedNodeUuids: [],
    zoom: 1,
    selectedNodeUuid: null,
  });
  expect(setZoom(pageB, 0)).toMatchObject({ ok: false, code: "invalid_zoom" });
  expect(setZoom(pageB, Number.NaN)).toMatchObject({ ok: false, code: "invalid_zoom" });
  expect(selectNode(pageB, "missing")).toMatchObject({
    ok: false,
    code: "missing_selected_node",
  });
  expect(toggleCollapsed(pageB, "missing")).toMatchObject({
    ok: false,
    code: "missing_selected_node",
  });

  const switched = switchViewRoot(selected.page, "c1");
  expect(switched.page.view.viewRootNodeUuid).toBe("c1");
  expect(pageB.view.viewRootNodeUuid).toBe("r");
  expect(pageB.state).toBe("ready");
});

test("node.graph event actions map to page FSM events", () => {
  expect(sessionEventForNodeGraphAction("ready", "ignore")).toBeNull();
  expect(sessionEventForNodeGraphAction("ready", "refresh")).toEqual({
    type: "scope_or_graph_changed",
  });
  expect(sessionEventForNodeGraphAction("refreshing", "reload")).toEqual({
    type: "scope_or_graph_changed",
  });
  expect(sessionEventForNodeGraphAction("stale", "refresh")).toEqual({
    type: "reload_or_reconnect",
  });
  expect(sessionEventForNodeGraphAction("ready", "disconnected")).toEqual({
    type: "connection_lost",
  });
  expect(sessionEventForNodeGraphAction("loading", "disconnected")).toBeNull();
  expect(sessionEventForNodeGraphAction("closed", "refresh")).toBeNull();
});

test("cross-worktree navigation rejects unauthorized requests and opens a separate scope", () => {
  const request = {
    targetWorktree: "wt-b",
    targetNodeUuid: "t",
    relationKind: "handed_off_to",
    correlationId: "corr-1",
  };
  const unauthorized = authorizeCrossWorktreeNavigation(request, {
    authorizedWorktrees: ["wt-a"],
  });
  expect(unauthorized).toMatchObject({
    ok: false,
    code: "authorization_missing",
    targetWorktree: "wt-b",
  });
  expect(unauthorized.hint).toContain("runtime graph access");
  expect("query" in unauthorized).toBe(false);

  const authorized = authorizeCrossWorktreeNavigation(request, {
    authorizedWorktrees: ["wt-a", "wt-b"],
  });
  expect(authorized.ok).toBe(true);
  expect(authorized.query).toEqual(request);

  const sourceOpened = openSessionPage({
    pageId: "source-page",
    sessionId: "session-a",
    rootNodeUuid: "s",
    worktreeScope: "wt-a",
  });
  const sourcePage = applyGraphResult(sourceOpened.page, 1, {
    root_node_uuids: ["s"],
    selected_node_uuid: null,
    nodes: [node("s", "prompt", { title: "Source root", worktree: "wt-a" })],
    edges: [],
    omitted_edge_count: 0,
  }).page;

  const targetRaw = {
    root_node_uuids: ["t"],
    selected_node_uuid: "t",
    nodes: [
      node("t", "prompt", { title: "Target root", worktree: "wt-b" }),
      node("u", "command", {
        parent: "t",
        title: "Target child",
        worktree: "wt-b",
        state: "completed",
      }),
    ],
    edges: [
      edge("e-target-spawn", "spawned", "t", "u"),
      edge("e-target-to-source", "retry_of", "t", "s"),
    ],
    omitted_edge_count: 0,
  };
  const opened = openTargetScopePage(
    sourcePage,
    "target-session",
    authorized.query,
    targetRaw,
  );
  expect(opened.ok).toBe(true);
  expect(opened.page.identity.pageId).not.toBe(sourcePage.identity.pageId);
  expect(opened.page.identity.sessionId).toBe("target-session");
  expect(opened.page.view.worktreeScope).toBe("wt-b");
  expect(opened.page.view.sessionRootNodeUuid).toBe("t");
  expect(opened.page.view.focusNodeUuid).toBe("t");
  expect(opened.page.state).toBe("ready");
  expect(opened.snapshot.model.nodes.map((entry: any) => entry.nodeUuid)).toEqual([
    "t",
    "u",
  ]);
  expect(opened.snapshot.model.hiddenCrossEdgeCount).toBe(1);
  expect(sourcePage.snapshot.model.nodes.map((entry: any) => entry.nodeUuid)).toEqual([
    "s",
  ]);

  const mismatchedRaw = {
    root_node_uuids: ["t"],
    selected_node_uuid: "t",
    nodes: [node("t", "prompt", { title: "Target root", worktree: "wt-a" })],
    edges: [],
    omitted_edge_count: 0,
  };
  expect(
    openTargetScopePage(sourcePage, "target-session", authorized.query, mismatchedRaw),
  ).toMatchObject({ ok: false, code: "target_projection_rejected" });
});

test("Research references validate explicit fields and fail closed", () => {
  const context = {
    scope: "research-1",
    version: "1",
    authorizedScopes: ["research-1"],
    authorizedRefs: ["auth-1"],
    runtimeProjectionAvailable: true,
    researchProjectionAvailable: true,
  };
  const exp = {
    sourceUuid: "exp-1",
    targetUuid: "runtime-1",
    relationKind: "EXP-runtime",
    scope: "research-1",
    version: "1",
    authorizationRef: "auth-1",
  };
  const expBefore = JSON.stringify(exp);
  const validated = validateResearchReference(exp, context);
  expect(validated.ok).toBe(true);
  expect(validated.plan).toMatchObject({
    readOnly: true,
    sourceGraph: "knowledge",
    targetGraph: "execution",
    targetUuid: "runtime-1",
  });
  expect("state" in validated.plan).toBe(false);
  expect("conclusion" in validated.plan).toBe(false);
  expect(JSON.stringify(exp)).toBe(expBefore);

  const conc = {
    ...exp,
    sourceUuid: "conc-1",
    targetUuid: "acceptance-1",
    relationKind: "CONC-acceptance",
  };
  expect(validateResearchReference(conc, context).plan.targetGraph).toBe("execution");

  const runtimeQuestion = {
    ...exp,
    sourceUuid: "runtime-1",
    targetUuid: "question-1",
    relationKind: "runtime-QUESTION",
  };
  expect(validateResearchReference(runtimeQuestion, context).plan.targetGraph).toBe(
    "question",
  );
  expect(
    validateResearchReference(
      { ...runtimeQuestion, relationKind: "runtime-KNOWLEDGE" },
      context,
    ).plan.targetGraph,
  ).toBe("knowledge");

  expect(
    validateResearchReference({ ...exp, authorizationRef: " " }, context),
  ).toMatchObject({ ok: false, code: "research_reference_incomplete" });
  expect(
    validateResearchReference({ ...exp, scope: "research-2" }, context),
  ).toMatchObject({ ok: false, code: "scope_mismatch" });
  expect(
    validateResearchReference(exp, { ...context, authorizedScopes: [] }),
  ).toMatchObject({ ok: false, code: "authorization_missing" });
  expect(
    validateResearchReference({ ...exp, version: "2" }, context),
  ).toMatchObject({ ok: false, code: "version_mismatch" });
  expect(
    validateResearchReference({ ...exp, authorizationRef: "auth-2" }, context),
  ).toMatchObject({ ok: false, code: "authorization_missing" });
  expect(
    validateResearchReference(exp, { ...context, runtimeProjectionAvailable: false }),
  ).toMatchObject({ ok: false, code: "projection_unavailable" });
  expect(
    validateResearchReference(runtimeQuestion, {
      ...context,
      researchProjectionAvailable: false,
    }),
  ).toMatchObject({ ok: false, code: "projection_unavailable" });
  expect(
    validateResearchReference({ ...exp, relationKind: "unknown" }, context),
  ).toMatchObject({ ok: false, code: "unsupported_relation_kind" });

  const executionJump = researchOpenRequest(
    validated.plan,
    { sessionId: "session-1", rootNodeUuid: "r", worktreeScope: "wt-a" },
    "corr-r1",
  );
  expect(executionJump.ok).toBe(true);
  expect(executionJump.command).toBe(TORCHO_VIEWER_OPEN_COMMAND);
  expect(executionJump.args.target).toEqual({
    view: "session_execution",
    sessionId: "session-1",
    rootNodeUuid: "r",
    worktreeScope: "wt-a",
    focusNodeUuid: "runtime-1",
  });

  const questionPlan = validateResearchReference(runtimeQuestion, context).plan;
  const questionJump = researchOpenRequest(
    questionPlan,
    { sessionId: "session-1", rootNodeUuid: "r", worktreeScope: "wt-a" },
    "corr-q1",
  );
  expect(questionJump.args.target).toEqual({
    view: "research_question",
    scope: "research-1",
    version: "1",
    focusUuid: "question-1",
  });
});

test("torcho-viewer interop uses public commands and preserves the frozen Wiki", () => {
  const opened = openSessionPageFromViewer("page-1", "corr-1");
  expect(opened).toEqual({
    ok: true,
    command: TORCHO_VIEWER_OPEN_COMMAND,
    args: {
      target: { view: "session_execution", pageId: "page-1" },
      correlationId: "corr-1",
    },
  });

  const back = returnToViewer(
    "page-1",
    { view: "frozen_wiki", changeId: "demo" },
    "corr-2",
  );
  expect(back).toEqual({
    ok: true,
    command: TORCHO_VIEWER_RETURN_COMMAND,
    args: {
      target: { view: "frozen_wiki", changeId: "demo" },
      correlationId: "corr-2",
    },
  });
  expect(
    returnToViewer("page-1", { view: "session_execution", pageId: "page-1" }, "corr-3"),
  ).toMatchObject({ ok: false, code: "viewer_target_mismatch" });
  expect(
    returnToViewer(
      "page-1",
      {
        view: "session_execution",
        sessionId: "session-1",
        rootNodeUuid: "r",
        worktreeScope: "wt-a",
        focusNodeUuid: "runtime-1",
      },
      "corr-4",
    ),
  ).toMatchObject({ ok: false, code: "viewer_target_mismatch" });

  expect(rejectLegacyOverlayCommand("task_graph.open")).toMatchObject({
    ok: false,
    code: "legacy_overlay_forbidden",
  });
  expect(rejectLegacyOverlayCommand("torcho_viewer.open").ok).toBe(true);
  expect(
    openViewerSlot("frozen_wiki", { view: "session_execution", pageId: "page-1" }),
  ).toMatchObject({ ok: false, code: "frozen_wiki_overwrite_forbidden" });
  expect(
    openViewerSlot("frozen_wiki", { view: "frozen_wiki", changeId: "demo" }),
  ).toEqual({ ok: true, domain: "frozen_wiki" });
  expect(
    openViewerSlot("task_graph", { view: "session_execution", pageId: "page-1" }),
  ).toEqual({ ok: true, domain: "session_execution" });
});

test("session-execution mod manifest and sources keep the page boundary", async () => {
  const manifest = JSON.parse(
    await readFile(
      new URL("../defaults/mods/session-execution/mod.json", import.meta.url),
      "utf8",
    ),
  );
  expect(manifest).toEqual({ place: "none", title: "Session execution" });

  const [contractSource, mainSource] = await Promise.all([
    readFile(
      new URL("../defaults/mods/session-execution/contract.js", import.meta.url),
      "utf8",
    ),
    readFile(
      new URL("../defaults/mods/session-execution/main.js", import.meta.url),
      "utf8",
    ),
  ]);
  for (const source of [contractSource, mainSource]) {
    expect(source).not.toMatch(/\bfrom\s+["'](fs|os|path|process|node:[^"']+)["']/);
    expect(source).not.toMatch(/\bBuffer\b/);
  }
  expect(mainSource).not.toMatch(/\btask_graph\.(open|close|status)\b/);
});

function element(): any {
  const node: any = { id: "", children: [] as any[], calls: {} as Record<string, any[]> };
  const el: any = new Proxy(node, {
    get(target, method: string) {
      if (method === "node") return target;
      return (...args: any[]) => {
        if (method === "id") target.id = args[0];
        else if (method === "child") target.children.push(args[0]?.node ?? args[0]);
        else if (method === "children") {
          target.children.push(...args[0].map((child: any) => child?.node ?? child));
        } else if (method === "when") {
          if (args[0]) args[1](el);
        } else {
          target.calls[method] = args;
        }
        return el;
      };
    },
  });
  return el;
}

function raw(node: any): any {
  return node?.node ?? node;
}

function findById(node: any, id: string): any {
  const current = raw(node);
  if (!current || typeof current !== "object") return undefined;
  if (current.id === id) return current;
  for (const child of current.children ?? []) {
    const found = findById(child, id);
    if (found) return found;
  }
  return undefined;
}

function textOf(node: any): string {
  const current = raw(node);
  if (typeof current === "string") return current;
  if (!current || typeof current !== "object") return "";
  return (current.children ?? []).map(textOf).join(" ");
}

const themeColors = {
  background: "#000",
  surface: "#111",
  border: "#222",
  foreground: "#fff",
  muted: "#aaa",
  dim: "#888",
  blocked: "#f55",
};

async function loadSessionExecutionView(
  rawProps: Record<string, unknown>,
  onRun: (name: string, args: unknown) => void,
) {
  const source = await readFile(
    new URL("../defaults/mods/session-execution/main.js", import.meta.url),
    "utf8",
  );
  const body = source
    .replace(/^import[\s\S]*?from\s+["'][^"']+["'];\n/gm, "")
    .replace("export default class SessionExecution", "class SessionExecution");
  const SessionExecution = new Function(
    "View",
    "div",
    "v_flex",
    "h_flex",
    "props",
    "run",
    "theme",
    "openSessionPage",
    "applyGraphResult",
    "dispatchSessionPageEvent",
    "switchViewRoot",
    "selectBreadcrumb",
    "validateResearchReference",
    "authorizeCrossWorktreeNavigation",
    "openSessionPageFromViewer",
    "returnToViewer",
    "researchOpenRequest",
    `${body}\nreturn SessionExecution;`,
  )(
    class {},
    element,
    element,
    element,
    () => rawProps,
    onRun,
    () => themeColors,
    openSessionPage,
    applyGraphResult,
    dispatchSessionPageEvent,
    switchViewRoot,
    selectBreadcrumb,
    validateResearchReference,
    authorizeCrossWorktreeNavigation,
    openSessionPageFromViewer,
    returnToViewer,
    researchOpenRequest,
  );
  const view = new SessionExecution();
  view.init({}, {});
  return view;
}

test("session-execution page renders scope, breadcrumbs, and guarded navigation", async () => {
  const calls: Array<{ name: string; args: unknown }> = [];
  const view = await loadSessionExecutionView(
    {
      ...identity(),
      changeId: "demo",
      snapshot: sampleRaw(),
      authorizedWorktrees: ["wt-a"],
      crossWorktreeRequest: {
        targetWorktree: "wt-b",
        targetNodeUuid: "t",
        relationKind: "handed_off_to",
        correlationId: "corr-1",
      },
    },
    (name, args) => calls.push({ name, args }),
  );
  const tree = view.render();
  const text = textOf(tree);
  expect(text).toContain("Root: r");
  expect(text).toContain("Worktree: wt-a");
  expect(text).toContain("Session root");
  expect(text).toContain("authorization_missing");
  expect(findById(tree, "session-cross-worktree-open")).toBeUndefined();
  expect(textOf(findById(tree, "session-node-c0"))).toContain("reason: failed");
  expect(textOf(findById(tree, "session-node-c0"))).toContain("exit: 7");
  expect(textOf(findById(tree, "session-node-c0"))).toContain("worktree: wt-a");
  expect(textOf(findById(tree, "session-node-c2"))).not.toContain("worktree:");

  findById(tree, "session-node-focus-c1").calls.on_click[0]();
  expect(
    calls.find((call) => call.name === "session_execution.switch_root")?.args,
  ).toMatchObject({
    pageId: "page-1",
    sessionRootNodeUuid: "r",
    viewRootNodeUuid: "c1",
    focusNodeUuid: "c1",
    worktreeScope: "wt-a",
  });

  findById(tree, "session-open-viewer").calls.on_click[0]();
  expect(calls).toContainEqual({
    name: "torcho_viewer.open",
    args: {
      target: { view: "session_execution", pageId: "page-1" },
      correlationId: "viewer-page-1",
    },
  });

  findById(tree, "session-return-viewer").calls.on_click[0]();
  expect(calls).toContainEqual({
    name: "torcho_viewer.return",
    args: {
      target: { view: "change", changeId: "demo" },
      correlationId: "return-page-1",
    },
  });

  const authorizedCalls: Array<{ name: string; args: unknown }> = [];
  const authorizedView = await loadSessionExecutionView(
    {
      ...identity(),
      snapshot: sampleRaw(),
      authorizedWorktrees: ["wt-a", "wt-b"],
      crossWorktreeRequest: {
        targetWorktree: "wt-b",
        targetNodeUuid: "t",
        relationKind: "handed_off_to",
        correlationId: "corr-1",
      },
    },
    (name, args) => authorizedCalls.push({ name, args }),
  );
  const authorizedTree = authorizedView.render();
  const openTarget = findById(authorizedTree, "session-cross-worktree-open");
  expect(openTarget).toBeDefined();
  openTarget.calls.on_click[0]();
  expect(authorizedCalls).toEqual([
    {
      name: "session_execution.navigate",
      args: {
        targetWorktree: "wt-b",
        targetNodeUuid: "t",
        relationKind: "handed_off_to",
        correlationId: "corr-1",
        sourcePageId: "page-1",
        targetSessionId: "session-1",
      },
    },
  ]);
});

test("session-execution mod preserves host view root and stale state", async () => {
  const view = await loadSessionExecutionView(
    {
      ...identity(),
      snapshot: sampleRaw(),
      viewRootNodeUuid: "c1",
      viewFocusNodeUuid: "c1",
      pageState: "stale",
      error: {
        code: "projection_unavailable",
        message: "Core projection is stale",
      },
    },
    () => {},
  );
  const tree = view.render();
  const text = textOf(tree);
  expect(text).toContain("stale · non-live");
  expect(text).toContain("View root: c1");
  expect(findById(tree, "session-breadcrumb-c1")).toBeDefined();
  expect(text).toContain("projection_unavailable");
});

test("session-execution mod routes frozen_wiki return and surfaces invalid return targets", async () => {
  const wikiCalls: Array<{ name: string; args: unknown }> = [];
  const wikiView = await loadSessionExecutionView(
    {
      ...identity(),
      snapshot: sampleRaw(),
      viewerTarget: { view: "frozen_wiki", changeId: "demo" },
    },
    (name, args) => wikiCalls.push({ name, args }),
  );
  findById(wikiView.render(), "session-return-viewer").calls.on_click[0]();
  expect(wikiCalls).toEqual([
    {
      name: "torcho_viewer.return",
      args: {
        target: { view: "frozen_wiki", changeId: "demo" },
        correlationId: "return-page-1",
      },
    },
  ]);

  const invalidCalls: Array<{ name: string; args: unknown }> = [];
  const invalidView = await loadSessionExecutionView(
    {
      ...identity(),
      snapshot: sampleRaw(),
      viewerTarget: { view: "session_execution", pageId: "page-1" },
    },
    (name, args) => invalidCalls.push({ name, args }),
  );
  findById(invalidView.render(), "session-return-viewer").calls.on_click[0]();
  expect(invalidCalls).toEqual([]);
  expect(textOf(invalidView.render())).toContain("viewer_target_mismatch");
});
