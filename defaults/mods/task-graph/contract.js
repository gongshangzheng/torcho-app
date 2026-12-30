// Pure task-graph contract and prop checks (Candidate A, no Node-only APIs).

export const COMPUTE_API_VERSION = 1;
export const BRIDGE_PROTOCOL_VERSION = 1;
export const WIKI_TOOLBAR_GUIDANCE =
  'Select "Design principles" in the page toolbar to view the read-only Wiki.';

export function isV1InputFile(fileName) {
  return fileName === "tasks.org";
}

export function normalizeOrgTaskCriteria(raw) {
  return raw
    .replace(/\r\n/g, "\n")
    .replace(/\r/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t]+$/, ""))
    .join("\n")
    .trim();
}

export function resolveChangeTitle(changeId, rootTitles) {
  if (Array.isArray(rootTitles) && rootTitles.length === 1) {
    const trimmed = String(rootTitles[0] ?? "").trim();
    if (trimmed.length > 0) return trimmed;
  }
  return changeId;
}

export function validateRelativePath(path, platform) {
  if (typeof path !== "string" || path.length === 0) {
    return { ok: false, code: "empty_path", message: "path is empty" };
  }
  if (path.includes("\0")) {
    return { ok: false, code: "nul_byte", message: "path contains a NUL byte" };
  }
  if (path.startsWith("/") || path.startsWith("\\") || /^[A-Za-z]:/.test(path)) {
    return { ok: false, code: "absolute_path", message: "absolute paths are not allowed" };
  }
  for (const segment of path.split(/[/\\]/)) {
    if (segment === "..") {
      return { ok: false, code: "parent_traversal", message: "parent directory traversal is not allowed" };
    }
    if (platform === "win32" && segment.length > 0 && segment !== "." && /[ .]$/.test(segment)) {
      return { ok: false, code: "windows_trailing_space_or_dot", message: `invalid Windows segment: ${segment}` };
    }
  }
  return { ok: true };
}

export function resolveTaskGraphProps(rawProps) {
  const props = rawProps && typeof rawProps === "object" ? rawProps : {};
  const root = typeof props.root === "string" ? props.root.trim() : "";
  const change = typeof props.change === "string" ? props.change.trim() : "";
  if (!root) {
    return { ok: false, code: "missing_root", message: "Select a local planning root (props.root)." };
  }
  if (!change) {
    return { ok: false, code: "missing_change", message: "Select an explicit change id (props.change)." };
  }
  if (change === "." || change === ".." || change.includes("/") || change.includes("\\")) {
    return { ok: false, code: "invalid_change", message: `Invalid change id: ${change}` };
  }
  return { ok: true, root, change };
}

export function validateComputeResponseV1(response) {
  if (!response || typeof response !== "object") {
    return { ok: false, code: "invalid_response", message: "Compute response must be an object." };
  }
  if (response.apiVersion !== COMPUTE_API_VERSION) {
    return {
      ok: false,
      code: "unsupported_api_version",
      message: `Unsupported apiVersion ${String(response.apiVersion)}; expected ${COMPUTE_API_VERSION}.`,
    };
  }
  if (response.status === "empty") {
    if (response.reason !== "no_tasks") {
      return { ok: false, code: "invalid_empty_reason", message: "Empty response must use reason \"no_tasks\"." };
    }
    return { ok: true, response };
  }
  if (response.status === "error") {
    if (!response.error || typeof response.error.code !== "string" || typeof response.error.message !== "string") {
      return { ok: false, code: "invalid_error", message: "Error response requires code and message." };
    }
    return { ok: true, response };
  }
  if (response.status === "ready") {
    const snapshot = response.snapshot;
    if (!snapshot || !Array.isArray(snapshot.nodes) || !Array.isArray(snapshot.edges)) {
      return { ok: false, code: "invalid_snapshot", message: "Ready response requires snapshot nodes and edges." };
    }
    const ids = new Set(snapshot.nodes.map((node) => node.id));
    for (const edge of snapshot.edges) {
      if (edge.kind !== "dependency") {
        return { ok: false, code: "invalid_edge_kind", message: `Unsupported edge kind: ${String(edge.kind)}` };
      }
      if (edge.status !== "resolved" || !ids.has(edge.from) || !ids.has(edge.to)) {
        return { ok: false, code: "dangling_edge", message: `Invalid dependency edge: ${edge.from} -> ${edge.to}` };
      }
    }
    return { ok: true, response };
  }
  return { ok: false, code: "unknown_status", message: `Unknown compute response status: ${String(response.status)}` };
}
