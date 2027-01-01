// Pure task-graph contract and Candidate A computation. No Node-only APIs.

export const COMPUTE_API_VERSION = 1;
export const BRIDGE_PROTOCOL_VERSION = 1;
export const SNAPSHOT_SCHEMA_VERSION = 1;
export const WIKI_TOOLBAR_GUIDANCE =
  'Select "Design principles" in the page toolbar to view the read-only Wiki.';

const PLATFORMS = new Set(["darwin", "linux", "win32"]);
const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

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

export function resolveTaskGraphProps(rawProps, platform = "linux") {
  const props = rawProps && typeof rawProps === "object" ? rawProps : {};
  const root = typeof props.root === "string" ? props.root.trim() : "";
  const rawChange = typeof props.change === "string" ? props.change : "";
  const change = rawChange.trim();
  if (!root) {
    return { ok: false, code: "missing_root", message: "Select a local planning root (props.root)." };
  }
  if (!change) {
    return { ok: false, code: "missing_change", message: "Select an explicit change id (props.change)." };
  }
  if (change === "." || change === ".." || change.includes("/") || change.includes("\\")) {
    return { ok: false, code: "invalid_change", message: `Invalid change id: ${change}` };
  }
  const pathCheck = validateRelativePath(rawChange, platform);
  if (!pathCheck.ok) {
    return { ok: false, code: pathCheck.code, message: pathCheck.message };
  }
  return { ok: true, root, change };
}

function computeError(code, message) {
  return {
    apiVersion: COMPUTE_API_VERSION,
    status: "error",
    error: { code, message },
    diagnostics: [],
  };
}

function heading(line) {
  const match = /^(\*+)[ \t]+(.+)$/.exec(line);
  return match ? { level: match[1].length, text: match[2] } : null;
}

function directChildSection(lines, start, parentLevel, name) {
  for (let i = start + 1; i < lines.length; i += 1) {
    const found = heading(lines[i]);
    if (!found) continue;
    if (found.level <= parentLevel) return "";
    if (found.level === parentLevel + 1 && found.text.trim() === name) {
      let end = i + 1;
      while (end < lines.length) {
        const next = heading(lines[end]);
        if (next && next.level <= found.level) break;
        end += 1;
      }
      return lines.slice(i + 1, end).join("\n").trim();
    }
  }
  return "";
}

function parseOrgTasks(orgText) {
  const lines = orgText.replace(/\r\n/g, "\n").replace(/\r/g, "\n").split("\n");
  const tasks = [];
  const stack = [];
  const ids = new Set();
  for (let i = 0; i < lines.length; i += 1) {
    const found = heading(lines[i]);
    if (!found) continue;
    const keyword = /^(TODO|DOING|VERIFY|WAITING|DONE|CANCELLED|ABORTED)(?:[ \t]+(.*))?$/.exec(found.text);
    if (!keyword) continue;
    while (stack.length > 0 && stack[stack.length - 1].level >= found.level) stack.pop();
    const properties = {};
    for (let j = i + 1; j < lines.length; j += 1) {
      if (heading(lines[j])) break;
      const property = /^\s*:([A-Za-z0-9_]+):(?:[ \t]*(.*))?$/.exec(lines[j]);
      if (property) properties[property[1].toUpperCase()] = (property[2] ?? "").trim();
    }
    const id = properties.ID;
    if (!id) {
      return { error: { code: "invalid_org", message: `Task at line ${i + 1} has no :ID: property` } };
    }
    if (ids.has(id)) {
      return { error: { code: "invalid_org", message: `Duplicate task id ${id}` } };
    }
    ids.add(id);
    const parent = stack[stack.length - 1];
    tasks.push({
      id,
      title: (keyword[2] ?? "").trim(),
      status: keyword[1],
      level: found.level,
      parentId: parent?.id,
      dependencies: (properties.DEPENDS_ON ?? "")
        .split(/[, \t]+/)
        .filter(Boolean)
        .map((value) => value.replace(/^id:/, "")),
      criteria: directChildSection(lines, i, found.level, "Criteria"),
    });
    stack.push(tasks[tasks.length - 1]);
  }
  return { tasks };
}

function utf8Bytes(text) {
  const bytes = [];
  for (let i = 0; i < text.length; i += 1) {
    let code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const low = text.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
        i += 1;
      }
    }
    if (code < 0x80) {
      bytes.push(code);
    } else if (code < 0x800) {
      bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    } else if (code < 0x10000) {
      bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    } else {
      bytes.push(
        0xf0 | (code >> 18),
        0x80 | ((code >> 12) & 0x3f),
        0x80 | ((code >> 6) & 0x3f),
        0x80 | (code & 0x3f),
      );
    }
  }
  return new Uint8Array(bytes);
}

function rotateRight(value, bits) {
  return (value >>> bits) | (value << (32 - bits));
}

function sha256Hex(text) {
  const bytes = utf8Bytes(text);
  const paddedLength = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLength);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const length = bytes.length * 8;
  padded[paddedLength - 4] = (length >>> 24) & 0xff;
  padded[paddedLength - 3] = (length >>> 16) & 0xff;
  padded[paddedLength - 2] = (length >>> 8) & 0xff;
  padded[paddedLength - 1] = length & 0xff;
  const h = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
  const w = new Uint32Array(64);
  for (let offset = 0; offset < padded.length; offset += 64) {
    for (let i = 0; i < 16; i += 1) {
      const at = offset + i * 4;
      w[i] = ((padded[at] << 24) | (padded[at + 1] << 16) | (padded[at + 2] << 8) | padded[at + 3]) >>> 0;
    }
    for (let i = 16; i < 64; i += 1) {
      const s0 = rotateRight(w[i - 15], 7) ^ rotateRight(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = rotateRight(w[i - 2], 17) ^ rotateRight(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let [a, b, c, d, e, f, g, hh] = h;
    for (let i = 0; i < 64; i += 1) {
      const s1 = rotateRight(e, 6) ^ rotateRight(e, 11) ^ rotateRight(e, 25);
      const ch = (e & f) ^ (~e & g);
      const t1 = (hh + s1 + ch + SHA256_K[i] + w[i]) >>> 0;
      const s0 = rotateRight(a, 2) ^ rotateRight(a, 13) ^ rotateRight(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (s0 + maj) >>> 0;
      hh = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    h[0] = (h[0] + a) >>> 0;
    h[1] = (h[1] + b) >>> 0;
    h[2] = (h[2] + c) >>> 0;
    h[3] = (h[3] + d) >>> 0;
    h[4] = (h[4] + e) >>> 0;
    h[5] = (h[5] + f) >>> 0;
    h[6] = (h[6] + g) >>> 0;
    h[7] = (h[7] + hh) >>> 0;
  }
  return Array.from(h, (word) => word.toString(16).padStart(8, "0")).join("");
}

export function revisionSha256(orgText) {
  return sha256Hex(orgText);
}

export function criteriaDigestSha256(rawCriteria) {
  return sha256Hex(normalizeOrgTaskCriteria(rawCriteria));
}

export async function computeSnapshot(request) {
  if (!request || typeof request !== "object") {
    return computeError("invalid_request", "Compute request must be an object.");
  }
  if (request.apiVersion !== COMPUTE_API_VERSION) {
    return computeError(
      "unsupported_api_version",
      `Unsupported apiVersion ${String(request.apiVersion)}; expected ${COMPUTE_API_VERSION}.`,
    );
  }
  if (!PLATFORMS.has(request.platform)) {
    return computeError("unsupported_platform", `Unsupported platform ${String(request.platform)}.`);
  }
  const changeId = typeof request.changeId === "string" ? request.changeId.trim() : "";
  if (!changeId) return computeError("invalid_change_id", "changeId must not be empty.");
  const pathCheck = validateRelativePath(changeId, request.platform);
  if (!pathCheck.ok || changeId.includes("/") || changeId.includes("\\")) {
    return computeError("invalid_change_id", pathCheck.ok ? "changeId must be one identifier." : pathCheck.message);
  }
  if (typeof request.orgText !== "string") {
    return computeError("invalid_org", "orgText must be the complete UTF-8 task document.");
  }

  const parsed = parseOrgTasks(request.orgText);
  if (parsed.error) return computeError(parsed.error.code, parsed.error.message);
  if (parsed.tasks.length === 0) {
    return {
      apiVersion: COMPUTE_API_VERSION,
      status: "empty",
      reason: "no_tasks",
      diagnostics: [],
    };
  }

  const nodes = parsed.tasks.map((task) => ({
    id: task.id,
    title: task.title,
    status: task.status,
    ...(task.parentId ? { parentId: task.parentId } : {}),
    ...(task.criteria ? { criteriaDigest: criteriaDigestSha256(task.criteria) } : {}),
    data: {},
  }));
  const byId = new Map(nodes.map((node) => [node.id, node]));
  const edges = [];
  const diagnostics = [];
  for (const task of parsed.tasks) {
    const unresolved = [];
    for (const prerequisite of task.dependencies) {
      if (!byId.has(prerequisite)) {
        unresolved.push(prerequisite);
        diagnostics.push({
          code: "unresolved_dependency",
          message: `task ${task.id} depends on missing prerequisite ${prerequisite}`,
          taskId: task.id,
          prerequisiteId: prerequisite,
        });
      } else {
        edges.push({
          from: prerequisite,
          to: task.id,
          kind: "dependency",
          status: "resolved",
        });
      }
    }
    if (unresolved.length > 0) byId.get(task.id).data.unresolvedDependencies = unresolved;
  }
  const roots = parsed.tasks.filter((task) => !task.parentId);
  return {
    apiVersion: COMPUTE_API_VERSION,
    status: "ready",
    snapshot: {
      schemaVersion: SNAPSHOT_SCHEMA_VERSION,
      change: {
        id: changeId,
        title: resolveChangeTitle(changeId, roots.map((task) => task.title)),
        revision: revisionSha256(request.orgText),
      },
      nodes,
      edges,
    },
    layout: {},
    diagnostics,
  };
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
