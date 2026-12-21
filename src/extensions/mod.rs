//! Host extension slots reserved for the post-MVP roadmap.
//!
//! Phase 2 opens the Bot region in its own WebView window; phase 3 opens the
//! task graph in its own GPUI diagram panel. Both are independent of the panel
//! that hosts the agent.
#![allow(dead_code)]

mod bot_region;
mod task_graph;

pub use bot_region::BOT_REGION;
pub use task_graph::TASK_GRAPH;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotKind {
    /// Separate WebView window, added in phase 2.
    WebViewWindow,
    /// Separate GPUI diagram panel, added in phase 3.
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
        assert_ne!(SLOTS[0].kind, SLOTS[1].kind);
    }
}
