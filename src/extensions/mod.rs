//! Host extension slots reserved for the post-MVP roadmap.
//!
//! The task graph opens in an embedded WebView panel on macOS; the Bot region
//! stays a separate WebView window. Both are independent of the panel that
//! hosts the agent.
#![allow(dead_code)]

mod bot_region;
pub(crate) mod permission_role_bridge;
pub(crate) mod session_execution;
pub(crate) mod session_graph;
mod task_graph;
pub(crate) mod task_graph_block;
pub(crate) mod task_graph_contract;
pub(crate) mod task_graph_host;
pub(crate) mod webview;

pub use bot_region::BOT_REGION;
pub use task_graph::TASK_GRAPH;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotKind {
    /// WebView-backed extension slot (separate window or embedded panel).
    WebViewWindow,
    /// GPUI diagram panel (reserved; the task graph uses the embedded WebView).
    GpuiDiagram,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExtensionSlot {
    pub id: &'static str,
    pub kind: SlotKind,
    pub summary: &'static str,
    pub data_contract: &'static str,
}

pub const SLOTS: [ExtensionSlot; 2] = [BOT_REGION, TASK_GRAPH];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_distinct() {
        assert_eq!(SLOTS.len(), 2);
        assert_ne!(SLOTS[0].id, SLOTS[1].id);
        assert_eq!(SLOTS[0].kind, SlotKind::WebViewWindow);
        assert_eq!(SLOTS[1].kind, SlotKind::WebViewWindow);
    }
}
