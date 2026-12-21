use super::{ExtensionSlot, SlotKind};

pub const BOT_REGION: ExtensionSlot = ExtensionSlot {
    id: "bot-region",
    kind: SlotKind::WebViewWindow,
    summary: "Bot region, opened in its own WebView window outside the agent panel",
    data_contract: "torcho-bot-architect",
};
