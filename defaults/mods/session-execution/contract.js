// Pure Session execution page contract. No Node-only APIs and no direct Core access.

export const PAGE_STATES = Object.freeze({
  loading: "loading",
  ready: "ready",
  refreshing: "refreshing",
  stale: "stale",
  error: "error",
  closed: "closed",
});

export const EDGE_KINDS = Object.freeze([
  "spawned",
  "verifies",
  "retry_of",
  "supersedes",
  "depends_on",
  "handed_off_to",
]);

export const EDGE_DIRECTIONS = Object.freeze({
  spawned: "creator_to_created",
  verifies: "verifier_to_target",
  retry_of: "retry_to_original",
  supersedes: "new_to_superseded",
  depends_on: "dependent_to_prerequisite",
  handed_off_to: "source_to_successor",
});

export const NODE_KINDS = Object.freeze([
  "root",
  "task",
  "prompt",
  "verify",
  "command",
  "decision",
]);

export const NODE_STATES = Object.freeze([
  "pending",
  "ready",
  "active",
  "waiting",
  "verifying",
  "completed",
  "failed",
  "cancelled",
]);

export const RESEARCH_RELATION_KINDS = Object.freeze({
  "EXP-runtime": { sourceGraph: "knowledge", targetGraph: "execution" },
  "CONC-acceptance": { sourceGraph: "knowledge", targetGraph: "execution" },
  "runtime-QUESTION": { sourceGraph: "execution", targetGraph: "question" },
  "runtime-KNOWLEDGE": { sourceGraph: "execution", targetGraph: "knowledge" },
});

export const VIEW_DOMAINS = Object.freeze({
  task_graph: "task_graph",
  frozen_wiki: "frozen_wiki",
  session_execution: "session_execution",
  research_question: "research_question",
  research_knowledge: "research_knowledge",
  research_execution: "research_execution",
});

export const TORCHO_VIEWER_OPEN_COMMAND = "torcho_viewer.open";
export const TORCHO_VIEWER_RETURN_COMMAND = "torcho_viewer.return";
export const LEGACY_TASK_GRAPH_COMMANDS = Object.freeze([
  "task_graph.open",
  "task_graph.close",
  "task_graph.status",
]);
export const AUTHORIZATION_MISSING_HINT =
  "Request runtime graph access to this worktree from an authorized coordinator, then retry.";
export const CONNECTION_LOST_MESSAGE = "Core node.graph connection or subscription was lost";

function failure(code, message, extra = {}) {
  return { ok: false, code, message, ...extra };
}

function nonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0;
}

function trimmed(value) {
  return typeof value === "string" ? value.trim() : "";
}

function nodeByUuid(graph, nodeUuid) {
  return graph.nodes.find((node) => node.node_uuid === nodeUuid);
}

function spawnedParent(graph, nodeUuid) {
  const edge = graph.spawnedEdges.find((candidate) => candidate.to_node_uuid === nodeUuid);
  return edge ? edge.from_node_uuid : null;
}

function pathFromRoot(graph, sessionRootNodeUuid, targetNodeUuid) {
  const chain = [];
  const visited = new Set();
  let cursor = targetNodeUuid;
  while (true) {
    if (visited.has(cursor)) {
      return failure("view_root_outside_session_root", `view root ${targetNodeUuid} does not descend from Session root ${sessionRootNodeUuid}`);
    }
    visited.add(cursor);
    chain.push(cursor);
    if (cursor === sessionRootNodeUuid) break;
    const parent = spawnedParent(graph, cursor);
    if (!parent) {
      return failure("view_root_outside_session_root", `view root ${targetNodeUuid} does not descend from Session root ${sessionRootNodeUuid}`);
    }
    if (!nodeByUuid(graph, parent)) {
      return failure("missing_spawned_ancestor", `node ${cursor} references missing spawned parent ${parent}`);
    }
    cursor = parent;
  }
  chain.reverse();
  return { ok: true, path: chain };
}

function descendsFrom(graph, ancestorNodeUuid, nodeUuid) {
  const visited = new Set();
  let cursor = nodeUuid;
  while (true) {
    if (cursor === ancestorNodeUuid) return true;
    if (visited.has(cursor)) return false;
    visited.add(cursor);
    const parent = spawnedParent(graph, cursor);
    if (!parent) return false;
    cursor = parent;
  }
}

export function validateSessionPageIdentity(raw) {
  const value = raw && typeof raw === "object" ? raw : {};
  const pageId = trimmed(value.pageId);
  const sessionId = trimmed(value.sessionId);
  const rootNodeUuid = trimmed(value.rootNodeUuid);
  const worktreeScope = trimmed(value.worktreeScope);
  const focusNodeUuid =
    value.focusNodeUuid == null ? null : trimmed(value.focusNodeUuid);
  if (!pageId) return failure("invalid_request", "pageId must not be empty");
  if (!sessionId) return failure("invalid_request", "sessionId must not be empty");
  if (!rootNodeUuid) return failure("invalid_request", "rootNodeUuid must not be empty");
  if (!worktreeScope) return failure("invalid_request", "worktreeScope must not be empty");
  if (value.focusNodeUuid != null && !focusNodeUuid) {
    return failure("invalid_request", "focusNodeUuid must not be empty when provided");
  }
  return {
    ok: true,
    identity: {
      pageId,
      sessionId,
      rootNodeUuid,
      worktreeScope,
      focusNodeUuid,
    },
  };
}

export function openSessionPage(rawIdentity) {
  const normalized = validateSessionPageIdentity(rawIdentity);
  if (!normalized.ok) return normalized;
  const { identity } = normalized;
  return {
    ok: true,
    page: {
      identity,
      state: PAGE_STATES.loading,
      generation: 1,
      snapshot: null,
      error: null,
      disposed: false,
      view: {
        pageId: identity.pageId,
        sessionId: identity.sessionId,
        sessionRootNodeUuid: identity.rootNodeUuid,
        worktreeScope: identity.worktreeScope,
        viewRootNodeUuid: identity.rootNodeUuid,
        focusNodeUuid: identity.focusNodeUuid,
      },
      viewState: {
        collapsedNodeUuids: [],
        zoom: 1,
        selectedNodeUuid: null,
      },
    },
    effect: { type: "begin_full_load", generation: 1 },
  };
}

export function validateNodeGraphSnapshot(raw, expectation = {}) {
  if (!raw || typeof raw !== "object") {
    return failure("invalid_response", "node.graph response must be an object");
  }
  if (!Array.isArray(raw.nodes) || !Array.isArray(raw.edges)) {
    return failure("invalid_response", "node.graph response requires nodes and edges arrays");
  }
  if (!Number.isInteger(raw.omitted_edge_count) || raw.omitted_edge_count < 0) {
    return failure(
      "invalid_response",
      "node.graph response requires a non-negative omitted_edge_count",
    );
  }
  const rootNodeUuids = Array.isArray(raw.root_node_uuids) ? raw.root_node_uuids : [];
  const nodesByUuid = new Map();
  for (const node of raw.nodes) {
    if (!node || typeof node !== "object" || !nonEmptyString(node.node_uuid)) {
      return failure("empty_node_uuid", "node.graph response contains an empty node_uuid");
    }
    if (nodesByUuid.has(node.node_uuid)) {
      return failure("duplicate_node_uuid", `node.graph response contains duplicate node_uuid ${node.node_uuid}`);
    }
    if (!NODE_KINDS.includes(node.node_kind)) {
      return failure(
        "unsupported_node_kind",
        `node.graph node ${node.node_uuid} has unsupported node_kind ${String(node.node_kind)}`,
      );
    }
    if (!NODE_STATES.includes(node.state)) {
      return failure(
        "unsupported_node_state",
        `node.graph node ${node.node_uuid} has unsupported state ${String(node.state)}`,
      );
    }
    if (node.node_kind !== "command" && node.command != null) {
      return failure(
        "unexpected_result_view",
        `node.graph ${node.node_kind} node ${node.node_uuid} carries a command result view`,
      );
    }
    nodesByUuid.set(node.node_uuid, node);
  }
  if (raw.nodes.length > 0 && rootNodeUuids.length === 0) {
    return failure("empty_roots", "node.graph response returned nodes without root_node_uuids");
  }
  const rootSet = new Set();
  for (const root of rootNodeUuids) {
    if (rootSet.has(root)) {
      return failure("duplicate_root_node", `node.graph response lists duplicate root_node_uuid ${root}`);
    }
    rootSet.add(root);
    if (!nodesByUuid.has(root)) {
      return failure("missing_root_node", `node.graph root_node_uuid ${root} is missing from nodes`);
    }
  }
  for (const expectedRoot of Array.isArray(expectation.rootNodeUuids) ? expectation.rootNodeUuids : []) {
    if (!rootSet.has(expectedRoot)) {
      return failure("missing_expected_root", `node.graph response is missing the requested Session root ${expectedRoot}`);
    }
  }
  if (raw.selected_node_uuid != null && !nodesByUuid.has(raw.selected_node_uuid)) {
    return failure(
      "missing_selected_node",
      `node.graph selected_node_uuid ${raw.selected_node_uuid} is missing from nodes`,
    );
  }
  if (
    expectation.focusNodeUuid != null &&
    raw.selected_node_uuid !== expectation.focusNodeUuid
  ) {
    return failure(
      "selected_node_mismatch",
      `node.graph selected node is ${raw.selected_node_uuid}, but the request focused ${expectation.focusNodeUuid}`,
    );
  }
  for (const node of raw.nodes) {
    if (
      expectation.worktreeUuid != null &&
      node.worktree_uuid != null &&
      node.worktree_uuid !== expectation.worktreeUuid
    ) {
      return failure(
        "worktree_mismatch",
        `node.graph node ${node.node_uuid} belongs to worktree ${node.worktree_uuid}, outside the authorized ${expectation.worktreeUuid}`,
      );
    }
    for (const parent of Array.isArray(node.parent_node_uuids) ? node.parent_node_uuids : []) {
      if (!nodesByUuid.has(parent)) {
        return failure(
          "missing_spawned_parent",
          `node.graph node ${node.node_uuid} references missing spawned parent ${parent}`,
        );
      }
    }
  }

  const edgeUuids = new Set();
  const relations = new Set();
  const spawnedParents = new Map();
  const spawnedEdges = [];
  const crossEdges = [];
  let hiddenCrossEdgeCount = 0;
  for (const edge of raw.edges) {
    if (!edge || typeof edge !== "object") {
      return failure("invalid_edge", "node.graph response contains an invalid edge");
    }
    if (!nonEmptyString(edge.edge_uuid)) {
      return failure("empty_edge_uuid", "node.graph response contains an empty edge_uuid");
    }
    if (edgeUuids.has(edge.edge_uuid)) {
      return failure("duplicate_edge_uuid", `node.graph response contains duplicate edge_uuid ${edge.edge_uuid}`);
    }
    edgeUuids.add(edge.edge_uuid);
    if (!nonEmptyString(edge.origin)) {
      return failure("empty_edge_origin", `node.graph edge ${edge.edge_uuid} has an empty origin`);
    }
    if (!nonEmptyString(edge.from_node_uuid) || !nonEmptyString(edge.to_node_uuid)) {
      return failure("empty_edge_endpoint", `node.graph edge ${edge.edge_uuid} has an empty endpoint`);
    }
    if (edge.from_node_uuid === edge.to_node_uuid) {
      return failure("self_loop_edge", `node.graph edge ${edge.edge_uuid} is a self-loop`);
    }
    if (!EDGE_KINDS.includes(edge.kind)) {
      return failure("unsupported_edge_kind", `node.graph edge ${edge.edge_uuid} has unsupported kind ${edge.kind}`);
    }
    const relationKey = `${edge.kind}:${edge.from_node_uuid}->${edge.to_node_uuid}`;
    if (relations.has(relationKey)) {
      return failure("duplicate_edge_relation", `node.graph response contains duplicate ${edge.kind} relation`);
    }
    relations.add(relationKey);
    if (edge.kind === "spawned") {
      if (!nodesByUuid.has(edge.from_node_uuid) || !nodesByUuid.has(edge.to_node_uuid)) {
        return failure(
          "dangling_spawned_edge",
          `node.graph spawned edge ${edge.edge_uuid} has a missing endpoint`,
        );
      }
      if (spawnedParents.has(edge.to_node_uuid)) {
        return failure(
          "multiple_spawned_parents",
          `node.graph node ${edge.to_node_uuid} has multiple spawned parent edges`,
        );
      }
      spawnedParents.set(edge.to_node_uuid, edge.from_node_uuid);
      spawnedEdges.push(edge);
    } else if (nodesByUuid.has(edge.from_node_uuid) && nodesByUuid.has(edge.to_node_uuid)) {
      crossEdges.push(edge);
    } else {
      hiddenCrossEdgeCount += 1;
    }
  }

  for (const node of raw.nodes) {
    const visited = new Set();
    let cursor = node.node_uuid;
    while (spawnedParents.has(cursor)) {
      if (visited.has(cursor)) {
        return failure("spawned_cycle", `node.graph spawned edges form a cycle at ${cursor}`);
      }
      visited.add(cursor);
      cursor = spawnedParents.get(cursor);
    }
  }

  for (const node of raw.nodes) {
    const declared = [...(Array.isArray(node.parent_node_uuids) ? node.parent_node_uuids : [])].sort();
    const actual = spawnedParents.has(node.node_uuid) ? [spawnedParents.get(node.node_uuid)] : [];
    if (declared.length !== actual.length || declared.some((parent, index) => parent !== actual[index])) {
      return failure(
        "parent_list_mismatch",
        `node.graph node ${node.node_uuid} has parent_node_uuids that disagree with spawned edges`,
      );
    }
    const isRoot = !spawnedParents.has(node.node_uuid);
    if (isRoot !== rootSet.has(node.node_uuid)) {
      return failure(
        "root_list_mismatch",
        `node.graph node ${node.node_uuid} has a root status that disagrees with root_node_uuids`,
      );
    }
  }

  const expectedRoots = Array.isArray(expectation.rootNodeUuids) ? expectation.rootNodeUuids : [];
  if (expectation.focusNodeUuid != null && expectedRoots.length > 0) {
    let cursor = expectation.focusNodeUuid;
    const visited = new Set();
    let reached = false;
    while (true) {
      if (expectedRoots.includes(cursor)) {
        reached = true;
        break;
      }
      if (visited.has(cursor)) break;
      visited.add(cursor);
      const parent = spawnedParents.get(cursor);
      if (!parent) break;
      cursor = parent;
    }
    if (!reached) {
      return failure(
        "focus_outside_expected_root",
        `node.graph focus ${expectation.focusNodeUuid} does not descend from expected Session root(s)`,
      );
    }
  }

  return {
    ok: true,
    graph: {
      rootNodeUuids: [...rootNodeUuids],
      selectedNodeUuid: raw.selected_node_uuid ?? null,
      nodes: raw.nodes,
      spawnedEdges,
      crossEdges,
      hiddenCrossEdgeCount,
      coreOmittedEdgeCount: Number.isInteger(raw.omitted_edge_count) ? raw.omitted_edge_count : 0,
    },
  };
}

export function buildSessionGraphModel(page, graph) {
  if (!page || !graph || !Array.isArray(graph.nodes)) {
    return failure("invalid_request", "page and validated graph are required");
  }
  const scopes = new Map();
  for (const node of graph.nodes) {
    if (node.worktree_uuid != null) {
      if (node.worktree_uuid !== page.view.worktreeScope) {
        return failure(
          "worktree_scope_mismatch",
          `node ${node.node_uuid} reports worktree ${node.worktree_uuid}, outside authorized scope ${page.view.worktreeScope}`,
        );
      }
      scopes.set(node.node_uuid, { worktreeUuid: node.worktree_uuid, scopeKnown: true });
    } else {
      scopes.set(node.node_uuid, { worktreeUuid: null, scopeKnown: false });
    }
  }
  const sessionRoot = page.view.sessionRootNodeUuid;
  const viewRoot = page.view.viewRootNodeUuid;
  if (!nodeByUuid(graph, sessionRoot)) {
    return failure("missing_session_root", `node.graph response is missing Session root ${sessionRoot}`);
  }
  if (!nodeByUuid(graph, viewRoot)) {
    return failure("missing_view_root", `node.graph response is missing view root ${viewRoot}`);
  }
  if (page.view.focusNodeUuid != null) {
    if (!nodeByUuid(graph, page.view.focusNodeUuid)) {
      return failure("missing_focus", `node.graph response is missing focus node ${page.view.focusNodeUuid}`);
    }
    if (!descendsFrom(graph, viewRoot, page.view.focusNodeUuid)) {
      return failure(
        "focus_outside_view_root",
        `focus node ${page.view.focusNodeUuid} does not descend from view root ${viewRoot}`,
      );
    }
  }
  const pathResult = pathFromRoot(graph, sessionRoot, viewRoot);
  if (!pathResult.ok) return pathResult;
  const breadcrumb = pathResult.path.map((nodeUuid) => ({
    nodeUuid,
    title: nodeByUuid(graph, nodeUuid).title ?? "",
  }));
  const nodes = graph.nodes.map((node) => ({
    nodeUuid: node.node_uuid,
    handle: node.handle,
    nodeKind: node.node_kind,
    title: node.title,
    summary: node.summary,
    state: node.state,
    attempt: node.attempt,
    revision: node.revision,
    worktreeUuid: scopes.get(node.node_uuid).worktreeUuid,
    worktreeScopeKnown: scopes.get(node.node_uuid).scopeKnown,
    commandResult: node.node_kind === "command" ? (node.command ?? null) : null,
  }));
  const edges = [...graph.spawnedEdges, ...graph.crossEdges].map((edge) => ({
    edgeUuid: edge.edge_uuid,
    kind: edge.kind,
    fromNodeUuid: edge.from_node_uuid,
    toNodeUuid: edge.to_node_uuid,
    direction: EDGE_DIRECTIONS[edge.kind],
    mainTree: edge.kind === "spawned",
  }));
  return {
    ok: true,
    model: {
      pageId: page.identity.pageId,
      sessionId: page.identity.sessionId,
      sessionRootNodeUuid: sessionRoot,
      viewRootNodeUuid: viewRoot,
      focusNodeUuid: page.view.focusNodeUuid,
      worktreeScope: page.view.worktreeScope,
      breadcrumb,
      nodes,
      edges,
      hiddenCrossEdgeCount: graph.hiddenCrossEdgeCount,
      coreOmittedEdgeCount: graph.coreOmittedEdgeCount,
      totalHiddenEdgeCount: graph.hiddenCrossEdgeCount + graph.coreOmittedEdgeCount,
    },
  };
}

function clonePage(page) {
  return {
    ...page,
    identity: { ...page.identity },
    view: { ...page.view },
    viewState: {
      ...page.viewState,
      collapsedNodeUuids: [...page.viewState.collapsedNodeUuids],
    },
  };
}

export function dispatchSessionPageEvent(page, event) {
  if (!page || !event || typeof event !== "object") {
    return failure("invalid_request", "page and event are required");
  }
  const next = clonePage(page);
  const type = event.type;
  switch (type) {
    case "snapshot_ok": {
      if (next.state !== PAGE_STATES.loading && next.state !== PAGE_STATES.refreshing) {
        return failure("invalid_transition", `event snapshot_ok is not valid in state ${next.state}`);
      }
      if (event.generation !== next.generation) {
        return failure("stale_generation", `response generation ${event.generation} is superseded by ${next.generation}`);
      }
      const previous = next.state;
      next.state = PAGE_STATES.ready;
      next.snapshot = event.snapshot;
      next.error = null;
      return {
        ok: true,
        page: next,
        effect: {
          type: previous === PAGE_STATES.loading ? "render_core_snapshot" : "replace_snapshot",
          generation: event.generation,
        },
      };
    }
    case "load_failed": {
      if (next.state !== PAGE_STATES.loading && next.state !== PAGE_STATES.refreshing) {
        return failure("invalid_transition", `event load_failed is not valid in state ${next.state}`);
      }
      if (event.generation !== next.generation) {
        return failure("stale_generation", `response generation ${event.generation} is superseded by ${next.generation}`);
      }
      const previous = next.state;
      next.error = event.error ?? { code: "projection_unavailable", message: "projection failed" };
      if (previous === PAGE_STATES.loading) {
        next.state = PAGE_STATES.error;
        return {
          ok: true,
          page: next,
          effect: { type: "show_projection_error", generation: event.generation },
        };
      }
      if (next.snapshot) {
        next.state = PAGE_STATES.stale;
        return { ok: true, page: next, effect: { type: "mark_stale_and_report" } };
      }
      next.state = PAGE_STATES.error;
      return { ok: true, page: next, effect: { type: "clear_and_report" } };
    }
    case "close_page": {
      if (next.state === PAGE_STATES.closed) {
        return failure("invalid_transition", "event close_page is not valid in state closed");
      }
      const previous = next.state;
      next.state = PAGE_STATES.closed;
      return {
        ok: true,
        page: next,
        effect: {
          type: previous === PAGE_STATES.loading ? "cancel_and_dispose" : "dispose_subscriptions",
        },
      };
    }
    case "scope_or_graph_changed": {
      if (next.state !== PAGE_STATES.ready && next.state !== PAGE_STATES.refreshing) {
        return failure(
          "invalid_transition",
          `event scope_or_graph_changed is not valid in state ${next.state}`,
        );
      }
      const superseded = next.state === PAGE_STATES.refreshing;
      next.generation += 1;
      next.state = PAGE_STATES.refreshing;
      return {
        ok: true,
        page: next,
        effect: {
          type: superseded ? "supersede_generation" : "start_new_generation",
          generation: next.generation,
        },
      };
    }
    case "connection_lost": {
      if (next.state !== PAGE_STATES.ready) {
        return failure("invalid_transition", `event connection_lost is not valid in state ${next.state}`);
      }
      if (next.snapshot) {
        next.state = PAGE_STATES.stale;
        return { ok: true, page: next, effect: { type: "mark_stale_and_keep_snapshot" } };
      }
      next.state = PAGE_STATES.error;
      next.error = { code: "connection_lost", message: CONNECTION_LOST_MESSAGE };
      return { ok: true, page: next, effect: { type: "clear_and_report_connection_error" } };
    }
    case "reload_or_reconnect": {
      if (next.state !== PAGE_STATES.stale) {
        return failure("invalid_transition", `event reload_or_reconnect is not valid in state ${next.state}`);
      }
      next.generation += 1;
      next.state = PAGE_STATES.refreshing;
      return {
        ok: true,
        page: next,
        effect: { type: "start_new_generation", generation: next.generation },
      };
    }
    case "retry_requested": {
      if (next.state !== PAGE_STATES.error) {
        return failure("invalid_transition", `event retry_requested is not valid in state ${next.state}`);
      }
      next.generation += 1;
      next.state = PAGE_STATES.refreshing;
      return {
        ok: true,
        page: next,
        effect: { type: "start_new_generation", generation: next.generation },
      };
    }
    case "dispose": {
      if (next.state !== PAGE_STATES.closed) {
        return failure("invalid_transition", `event dispose is not valid in state ${next.state}`);
      }
      if (next.disposed) {
        return failure("already_disposed", "session page is already disposed");
      }
      next.disposed = true;
      return { ok: true, page: next, effect: { type: "finish" } };
    }
    default:
      return failure("invalid_transition", `unknown event ${String(type)}`);
  }
}

export function sessionEventForNodeGraphAction(state, action) {
  if (action === "ignore") return null;
  if (action === "refresh" || action === "reload") {
    if (state === PAGE_STATES.ready || state === PAGE_STATES.refreshing) {
      return { type: "scope_or_graph_changed" };
    }
    if (state === PAGE_STATES.stale) return { type: "reload_or_reconnect" };
    return null;
  }
  if (action === "disconnected") {
    return state === PAGE_STATES.ready ? { type: "connection_lost" } : null;
  }
  return null;
}

export function applyGraphResult(page, generation, raw, expectation = {}) {
  if (generation !== page.generation) {
    return failure("stale_generation", `response generation ${generation} is superseded by ${page.generation}`);
  }
  const validated = validateNodeGraphSnapshot(raw, {
    rootNodeUuids: [page.view.sessionRootNodeUuid],
    worktreeUuid: page.view.worktreeScope,
    ...expectation,
  });
  if (!validated.ok) {
    return dispatchSessionPageEvent(page, {
      type: "load_failed",
      generation,
      error: { code: validated.code, message: validated.message },
    });
  }
  const model = buildSessionGraphModel(page, validated.graph);
  if (!model.ok) {
    return dispatchSessionPageEvent(page, {
      type: "load_failed",
      generation,
      error: { code: model.code, message: model.message },
    });
  }
  return dispatchSessionPageEvent(page, {
    type: "snapshot_ok",
    generation,
    snapshot: {
      graph: validated.graph,
      view: { ...page.view },
      breadcrumb: model.model.breadcrumb,
      model: model.model,
    },
  });
}

export function switchViewRoot(page, targetNodeUuid) {
  if (!page?.snapshot) {
    return failure("missing_view_root", `node.graph response is missing view root ${targetNodeUuid}`);
  }
  if (page.state !== PAGE_STATES.ready) {
    return failure("invalid_transition", `event scope_or_graph_changed is not valid in state ${page.state}`);
  }
  const graph = page.snapshot.graph;
  if (!nodeByUuid(graph, targetNodeUuid)) {
    return failure("missing_view_root", `node.graph response is missing view root ${targetNodeUuid}`);
  }
  const path = pathFromRoot(graph, page.view.sessionRootNodeUuid, targetNodeUuid);
  if (!path.ok) return path;
  const nextView = {
    ...page.view,
    viewRootNodeUuid: targetNodeUuid,
    focusNodeUuid: targetNodeUuid === page.view.sessionRootNodeUuid ? null : targetNodeUuid,
  };
  return dispatchSessionPageEvent({ ...page, view: nextView }, { type: "scope_or_graph_changed" });
}

export function selectBreadcrumb(page, targetNodeUuid) {
  if (!page?.snapshot) {
    return failure("missing_view_root", `node.graph response is missing view root ${targetNodeUuid}`);
  }
  const path = pathFromRoot(
    page.snapshot.graph,
    page.view.sessionRootNodeUuid,
    page.view.viewRootNodeUuid,
  );
  if (!path.ok) return path;
  if (!path.path.includes(targetNodeUuid)) {
    return failure(
      "breadcrumb_target_not_ancestor",
      `breadcrumb target ${targetNodeUuid} is not on the current root path`,
    );
  }
  return switchViewRoot(page, targetNodeUuid);
}

export function returnToSessionRoot(page) {
  return selectBreadcrumb(page, page.view.sessionRootNodeUuid);
}

export function toggleCollapsed(page, nodeUuid) {
  if (!page?.snapshot || !nodeByUuid(page.snapshot.graph, nodeUuid)) {
    return failure("missing_selected_node", `selected node ${nodeUuid} is absent from the current snapshot`);
  }
  const next = clonePage(page);
  if (next.viewState.collapsedNodeUuids.includes(nodeUuid)) {
    next.viewState.collapsedNodeUuids = next.viewState.collapsedNodeUuids.filter(
      (candidate) => candidate !== nodeUuid,
    );
  } else {
    next.viewState.collapsedNodeUuids.push(nodeUuid);
  }
  return { ok: true, page: next };
}

export function setZoom(page, zoom) {
  if (!Number.isFinite(zoom) || zoom <= 0) {
    return failure("invalid_zoom", "zoom must be a positive finite number");
  }
  const next = clonePage(page);
  next.viewState.zoom = zoom;
  return { ok: true, page: next };
}

export function selectNode(page, nodeUuid) {
  if (nodeUuid == null) {
    const next = clonePage(page);
    next.viewState.selectedNodeUuid = null;
    return { ok: true, page: next };
  }
  if (!page?.snapshot || !nodeByUuid(page.snapshot.graph, nodeUuid)) {
    return failure("missing_selected_node", `selected node ${nodeUuid} is absent from the current snapshot`);
  }
  const next = clonePage(page);
  next.viewState.selectedNodeUuid = nodeUuid;
  return { ok: true, page: next };
}

export function authorizeCrossWorktreeNavigation(request, access) {
  const targetWorktree = trimmed(request?.targetWorktree);
  const targetNodeUuid = trimmed(request?.targetNodeUuid);
  const relationKind = request?.relationKind;
  const correlationId = trimmed(request?.correlationId);
  if (!targetWorktree) {
    return failure("invalid_request", "targetWorktree must not be empty");
  }
  if (!targetNodeUuid) {
    return failure("invalid_request", "targetNodeUuid must not be empty");
  }
  if (!EDGE_KINDS.includes(relationKind)) {
    return failure("invalid_request", `unsupported relationKind ${String(relationKind)}`);
  }
  if (!correlationId) {
    return failure("invalid_request", "correlationId must not be empty");
  }
  const authorized = Array.isArray(access?.authorizedWorktrees)
    ? access.authorizedWorktrees
    : [];
  if (!authorized.includes(targetWorktree)) {
    return failure(
      "authorization_missing",
      `authorization_missing: runtime graph access to worktree ${targetWorktree} is not granted`,
      { targetWorktree, hint: AUTHORIZATION_MISSING_HINT },
    );
  }
  return {
    ok: true,
    query: { targetWorktree, targetNodeUuid, relationKind, correlationId },
  };
}

export function openTargetScopePage(sourcePage, targetSessionId, query, raw) {
  const validated = validateNodeGraphSnapshot(raw, {
    rootNodeUuids: [],
    focusNodeUuid: query.targetNodeUuid,
    worktreeUuid: query.targetWorktree,
  });
  if (!validated.ok) {
    return failure("target_projection_rejected", `target worktree projection was rejected: ${validated.message}`);
  }
  const graph = validated.graph;
  if (!nodeByUuid(graph, query.targetNodeUuid)) {
    return failure("missing_focus", `node.graph response is missing focus node ${query.targetNodeUuid}`);
  }
  let root = query.targetNodeUuid;
  const visited = new Set();
  while (spawnedParent(graph, root)) {
    if (visited.has(root)) {
      return failure("target_projection_rejected", "target spawned chain contains a cycle");
    }
    visited.add(root);
    root = spawnedParent(graph, root);
  }
  const identity = {
    pageId: `${sourcePage.identity.pageId}:target:${query.correlationId}`,
    sessionId: trimmed(targetSessionId),
    rootNodeUuid: root,
    worktreeScope: query.targetWorktree,
    focusNodeUuid: query.targetNodeUuid,
  };
  const opened = openSessionPage(identity);
  if (!opened.ok) return opened;
  const applied = applyGraphResult(opened.page, 1, raw, {
    rootNodeUuids: [root],
    focusNodeUuid: query.targetNodeUuid,
    worktreeUuid: query.targetWorktree,
  });
  if (!applied.ok) return applied;
  return {
    ok: true,
    page: applied.page,
    snapshot: applied.page.snapshot,
    sourcePageId: sourcePage.identity.pageId,
    correlationId: query.correlationId,
  };
}

export function validateResearchReference(reference, context) {
  const fields = [
    ["sourceUuid", reference?.sourceUuid],
    ["targetUuid", reference?.targetUuid],
    ["scope", reference?.scope],
    ["version", reference?.version],
    ["authorizationRef", reference?.authorizationRef],
  ];
  for (const [field, value] of fields) {
    if (!nonEmptyString(value)) {
      return failure(
        "research_reference_incomplete",
        `Research cross-graph reference field ${field} must not be empty`,
      );
    }
  }
  const relation = RESEARCH_RELATION_KINDS[reference.relationKind];
  if (!relation) {
    return failure(
      "unsupported_relation_kind",
      `unsupported Research relation kind ${String(reference.relationKind)}`,
    );
  }
  if (reference.scope !== context?.scope) {
    return failure(
      "scope_mismatch",
      `Research reference scope ${reference.scope} does not match active scope ${String(context?.scope)}`,
    );
  }
  const authorizedScopes = Array.isArray(context?.authorizedScopes)
    ? context.authorizedScopes
    : [];
  if (!authorizedScopes.includes(reference.scope)) {
    return failure(
      "authorization_missing",
      `authorization_missing: Research reference scope ${reference.scope} is not authorized`,
      { scope: reference.scope, hint: AUTHORIZATION_MISSING_HINT },
    );
  }
  if (reference.version !== context.version) {
    return failure(
      "version_mismatch",
      `Research projection version ${reference.version} does not match required version ${String(context.version)}`,
    );
  }
  const authorizedRefs = Array.isArray(context.authorizedRefs) ? context.authorizedRefs : [];
  if (!authorizedRefs.includes(reference.authorizationRef)) {
    return failure(
      "authorization_missing",
      `authorization_missing: Research reference scope ${reference.scope} is not authorized`,
      { scope: reference.scope, hint: AUTHORIZATION_MISSING_HINT },
    );
  }
  const available =
    relation.targetGraph === "execution"
      ? context.runtimeProjectionAvailable !== false
      : context.researchProjectionAvailable !== false;
  if (!available) {
    return failure(
      "projection_unavailable",
      "the target Research or runtime projection is unavailable",
    );
  }
  return {
    ok: true,
    plan: {
      readOnly: true,
      sourceUuid: reference.sourceUuid,
      targetUuid: reference.targetUuid,
      relationKind: reference.relationKind,
      sourceGraph: relation.sourceGraph,
      targetGraph: relation.targetGraph,
      scope: reference.scope,
      version: reference.version,
      authorizationRef: reference.authorizationRef,
    },
  };
}

export function researchOpenRequest(plan, sessionContext, correlationId) {
  if (!plan || plan.readOnly !== true) {
    return failure("invalid_request", "validated Research plan is required");
  }
  if (!nonEmptyString(correlationId)) {
    return failure("invalid_request", "correlationId must not be empty");
  }
  let target;
  if (plan.targetGraph === "execution") {
    if (
      !nonEmptyString(sessionContext?.sessionId) ||
      !nonEmptyString(sessionContext?.rootNodeUuid) ||
      !nonEmptyString(sessionContext?.worktreeScope)
    ) {
      return failure(
        "invalid_request",
        "execution target requires sessionId, rootNodeUuid, and worktreeScope",
      );
    }
    target = {
      view: "session_execution",
      sessionId: sessionContext.sessionId,
      rootNodeUuid: sessionContext.rootNodeUuid,
      worktreeScope: sessionContext.worktreeScope,
      focusNodeUuid: plan.targetUuid,
    };
  } else if (plan.targetGraph === "question") {
    target = {
      view: "research_question",
      scope: plan.scope,
      version: plan.version,
      focusUuid: plan.targetUuid,
    };
  } else if (plan.targetGraph === "knowledge") {
    target = {
      view: "research_knowledge",
      scope: plan.scope,
      version: plan.version,
      focusUuid: plan.targetUuid,
    };
  } else {
    return failure("invalid_request", `unsupported target graph ${String(plan.targetGraph)}`);
  }
  return {
    ok: true,
    command: TORCHO_VIEWER_OPEN_COMMAND,
    args: { target, correlationId },
  };
}

function validateViewerTarget(target) {
  if (!target || typeof target !== "object") {
    return failure("invalid_request", "torcho-viewer target must be an object");
  }
  if (target.view === "change" || target.view === "frozen_wiki") {
    if (!nonEmptyString(target.changeId)) {
      return failure("invalid_request", "changeId must not be empty");
    }
    return { ok: true };
  }
  if (target.view === "session_execution") {
    if (nonEmptyString(target.pageId)) return { ok: true };
    if (
      nonEmptyString(target.sessionId) &&
      nonEmptyString(target.rootNodeUuid) &&
      nonEmptyString(target.worktreeScope) &&
      nonEmptyString(target.focusNodeUuid)
    ) {
      return { ok: true };
    }
    return failure(
      "invalid_request",
      "session_execution target requires pageId or sessionId, rootNodeUuid, worktreeScope, and focusNodeUuid",
    );
  }
  if (target.view === "research_execution") {
    if (!nonEmptyString(target.pageId)) {
      return failure("invalid_request", "pageId must not be empty");
    }
    return { ok: true };
  }
  if (target.view === "research_question" || target.view === "research_knowledge") {
    if (!nonEmptyString(target.scope)) {
      return failure("invalid_request", "scope must not be empty");
    }
    if (!nonEmptyString(target.version)) {
      return failure("invalid_request", "version must not be empty");
    }
    if (target.focusUuid != null && !nonEmptyString(target.focusUuid)) {
      return failure("invalid_request", "focusUuid must not be empty when provided");
    }
    return { ok: true };
  }
  return failure("invalid_request", `unknown torcho-viewer target ${String(target.view)}`);
}

function domainOfTarget(target) {
  return target.view;
}

export function openSessionPageFromViewer(pageId, correlationId) {
  if (!nonEmptyString(pageId)) {
    return failure("invalid_request", "pageId must not be empty");
  }
  if (!nonEmptyString(correlationId)) {
    return failure("invalid_request", "correlationId must not be empty");
  }
  return {
    ok: true,
    command: TORCHO_VIEWER_OPEN_COMMAND,
    args: {
      target: { view: "session_execution", pageId },
      correlationId,
    },
  };
}

export function returnToViewer(fromPageId, target, correlationId) {
  if (!nonEmptyString(fromPageId)) {
    return failure("invalid_request", "pageId must not be empty");
  }
  if (!nonEmptyString(correlationId)) {
    return failure("invalid_request", "correlationId must not be empty");
  }
  const validated = validateViewerTarget(target);
  if (!validated.ok) return validated;
  if (target.view === "session_execution") {
    return failure("viewer_target_mismatch", "the requested torcho-viewer return target is invalid");
  }
  return {
    ok: true,
    command: TORCHO_VIEWER_RETURN_COMMAND,
    args: { target, correlationId },
  };
}

export function rejectLegacyOverlayCommand(command) {
  if (LEGACY_TASK_GRAPH_COMMANDS.includes(command)) {
    return failure(
      "legacy_overlay_forbidden",
      `legacy task graph overlay command ${command} is not a Session execution page entry`,
    );
  }
  return { ok: true };
}

export function openViewerSlot(currentDomain, target) {
  const validated = validateViewerTarget(target);
  if (!validated.ok) return validated;
  if (
    currentDomain === VIEW_DOMAINS.frozen_wiki &&
    (target.view === "session_execution" || target.view === "research_execution")
  ) {
    return failure(
      "frozen_wiki_overwrite_forbidden",
      "the frozen Wiki view must not be overwritten by a runtime graph page",
    );
  }
  return { ok: true, domain: domainOfTarget(target) };
}
