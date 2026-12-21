use super::{ExtensionSlot, SlotKind};

pub const TASK_GRAPH: ExtensionSlot = ExtensionSlot {
    id: "task-graph",
    kind: SlotKind::GpuiDiagram,
    summary: "Task graph, drawn in its own GPUI diagram panel with FSM states, lanes and waves",
    data_contract: "tspec task graph snapshot JSON",
};
