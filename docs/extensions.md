# Host extension slots

The app reserves two host extension slots for the post-MVP roadmap. Neither is
active yet: this page records where they attach so later work does not grow
inside the panel that hosts the agent.

The declarations live in `src/extensions/`.

## Bot region

The Bot region opens in its own WebView window (phase 2 of the roadmap). It does
not render inside the agent's panel, and the MVP ships no Bot list, status or
control UI. Its behavior is defined by the `torcho-bot-architect` project.

## Task graph view

The task graph view uses `SlotKind::WebViewWindow` and opens in an embedded
WebView panel (on macOS; phase 3 of the roadmap) that draws the finite state
machine states, lanes and waves of a task set. It reads the `tspec graph`
snapshot JSON contract: tspec is the only producer of that document, and
torcho-core, torcho-app and spec-viz are consumers.

[Back to Torcho](../README.md)
