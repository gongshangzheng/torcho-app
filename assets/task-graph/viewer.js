import { computeSnapshot, validateComputeResponseV1 } from "./compute.js";

const BRIDGE_PROTOCOL_VERSION = 1;
const page = document.querySelector("#task-graph");
const title = document.querySelector("#title");
const status = document.querySelector("#status");
const tasks = document.querySelector("#tasks");
const dependencies = document.querySelector("#dependencies");
const diagnostics = document.querySelector("#diagnostics");

let activeEnvelope = null;
let directGeneration = 0;

function postToHost(message) {
  globalThis.webkit?.messageHandlers?.taskGraph?.postMessage(message);
}

function setStatus(text, state) {
  status.textContent = text;
  page.dataset.state = state;
}

function taskRow(node) {
  const row = document.createElement("li");
  row.className = "task";
  const taskStatus = document.createElement("span");
  taskStatus.className = "task-state";
  taskStatus.textContent = node.status ?? "UNKNOWN";
  const taskTitle = document.createElement("span");
  taskTitle.textContent = node.title || node.id;
  const taskId = document.createElement("span");
  taskId.className = "task-id";
  taskId.textContent = node.parentId ? `${node.id} · parent ${node.parentId}` : node.id;
  row.append(taskStatus, taskTitle, taskId);
  return row;
}

function diagnosticRow(item) {
  const row = document.createElement("li");
  row.className = "diagnostic";
  row.textContent = `${item.code}: ${item.message}`;
  return row;
}

function renderReady(response) {
  title.textContent = response.snapshot.change.title;
  tasks.replaceChildren(...response.snapshot.nodes.map(taskRow));
  dependencies.replaceChildren(
    ...response.snapshot.edges.map((edge) => {
      const row = document.createElement("li");
      row.textContent = `${edge.from} → ${edge.to}`;
      return row;
    }),
  );
  diagnostics.replaceChildren(...(response.diagnostics ?? []).map(diagnosticRow));
  setStatus(`Ready · ${response.snapshot.change.revision.slice(0, 12)}`, "ready");
}

function renderFailure(error) {
  tasks.replaceChildren();
  dependencies.replaceChildren();
  diagnostics.replaceChildren();
  const row = document.createElement("li");
  row.className = "diagnostic";
  row.textContent = `${error.code}: ${error.message}`;
  diagnostics.append(row);
  setStatus(`${error.code}: ${error.message}`, "error");
}

function renderResponse(request, response) {
  const checked = validateComputeResponseV1(response);
  if (!checked.ok) {
    const failure = { code: checked.code, message: checked.message };
    renderFailure(failure);
    return { apiVersion: 1, status: "error", error: failure, diagnostics: [] };
  }
  if (checked.response.status === "ready") {
    renderReady(checked.response);
  } else if (checked.response.status === "empty") {
    title.textContent = request?.changeId ?? "Task graph";
    tasks.replaceChildren();
    dependencies.replaceChildren();
    diagnostics.replaceChildren();
    setStatus("No tasks in this change", "empty");
  } else {
    renderFailure(checked.response.error);
  }
  return checked.response;
}

function isEnvelopeCurrent(envelope) {
  return (
    activeEnvelope !== null &&
    activeEnvelope.blockId === envelope.blockId &&
    activeEnvelope.incarnation === envelope.incarnation &&
    activeEnvelope.generation === envelope.generation
  );
}

function validateEnvelope(message) {
  if (!message || typeof message !== "object") {
    return { ok: false, reason: "invalid_envelope" };
  }
  if (message.version !== BRIDGE_PROTOCOL_VERSION) {
    return { ok: false, reason: "unsupported_bridge_version" };
  }
  if (message.type !== "compute") {
    return { ok: false, reason: "unsupported_message_type" };
  }
  if (typeof message.blockId !== "string" || message.blockId.length === 0) {
    return { ok: false, reason: "invalid_block_id" };
  }
  if (!Number.isInteger(message.incarnation) || message.incarnation < 0) {
    return { ok: false, reason: "invalid_incarnation" };
  }
  if (!Number.isInteger(message.generation) || message.generation < 1) {
    return { ok: false, reason: "invalid_generation" };
  }
  return {
    ok: true,
    envelope: {
      blockId: message.blockId,
      incarnation: message.incarnation,
      generation: message.generation,
      request: message.request,
    },
  };
}

export async function compute(request, isCurrent = null) {
  const currentDirect = isCurrent ? 0 : (directGeneration += 1);
  const token = isCurrent ?? (() => activeEnvelope === null && currentDirect === directGeneration);
  setStatus("Computing", "opening");
  let raw;
  try {
    raw = await computeSnapshot(request);
  } catch (error) {
    raw = {
      apiVersion: 1,
      status: "error",
      error: {
        code: "compute_failed",
        message: error instanceof Error ? error.message : String(error),
      },
      diagnostics: [],
    };
  }
  if (!token()) return null;
  return renderResponse(request, raw);
}

export async function receive(message) {
  const checked = validateEnvelope(message);
  if (!checked.ok) return { accepted: false, reason: checked.reason };
  const { envelope } = checked;
  if (activeEnvelope !== null) {
    if (envelope.blockId !== activeEnvelope.blockId) {
      return { accepted: false, reason: "foreign_block" };
    }
    if (envelope.incarnation < activeEnvelope.incarnation) {
      return { accepted: false, reason: "stale_incarnation" };
    }
    if (
      envelope.incarnation === activeEnvelope.incarnation &&
      envelope.generation <= activeEnvelope.generation
    ) {
      return { accepted: false, reason: "stale_generation" };
    }
  }
  activeEnvelope = {
    blockId: envelope.blockId,
    incarnation: envelope.incarnation,
    generation: envelope.generation,
  };
  const response = await compute(envelope.request, () => isEnvelopeCurrent(envelope));
  if (response === null) return { accepted: false, reason: "superseded" };
  postToHost({
    version: BRIDGE_PROTOCOL_VERSION,
    type: "response",
    blockId: envelope.blockId,
    incarnation: envelope.incarnation,
    generation: envelope.generation,
    response,
  });
  return { accepted: true, response };
}

globalThis.torchoTaskGraph = Object.freeze({ version: BRIDGE_PROTOCOL_VERSION, compute, receive });
postToHost({ version: BRIDGE_PROTOCOL_VERSION, type: "ready" });
