use super::{ExtensionSlot, SlotKind};

pub const TASK_GRAPH: ExtensionSlot = ExtensionSlot {
    id: "task-graph",
    kind: SlotKind::WebViewWindow,
    summary: "Task graph, shown in an embedded WebView panel with FSM states, lanes and waves",
    data_contract: "tspec task graph snapshot JSON",
};
