import { computeSnapshot } from "./compute.js";

const page = document.querySelector("#task-graph");
const title = document.querySelector("#title");
const status = document.querySelector("#status");
const tasks = document.querySelector("#tasks");
const dependencies = document.querySelector("#dependencies");
const diagnostics = document.querySelector("#diagnostics");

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
  taskId.textContent = node.id;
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

export async function compute(request) {
  setStatus("Computing", "opening");
  try {
    const response = await computeSnapshot(request);
    if (response.status === "ready") {
      renderReady(response);
    } else if (response.status === "empty") {
      title.textContent = request.changeId;
      tasks.replaceChildren();
      dependencies.replaceChildren();
      diagnostics.replaceChildren();
      setStatus("No tasks in this change", "empty");
    } else {
      renderFailure(response.error);
    }
    return response;
  } catch (error) {
    const failure = {
      code: "compute_failed",
      message: error instanceof Error ? error.message : String(error),
    };
    renderFailure(failure);
    return { apiVersion: 1, status: "error", error: failure, diagnostics: [] };
  }
}

globalThis.torchoTaskGraph = Object.freeze({ version: 1, compute });
globalThis.webkit?.messageHandlers?.taskGraph?.postMessage({ version: 1, type: "ready" });
