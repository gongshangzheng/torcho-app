// Workspace task-graph block (Candidate A, strictly on-demand, read-only).
// No background daemon, no Node/Bun runtime dependency, and no legacy task_graph.* fallback.

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props, run, theme } from "herdr";
import { WIKI_TOOLBAR_GUIDANCE, resolveTaskGraphProps } from "./contract.js";

export default class TaskGraph extends View {
  render() {
    const t = theme();
    const resolved = resolveTaskGraphProps(props());
    const body = resolved.ok
      ? v_flex()
          .gap(8)
          .child(div().text_size(12).text_color(t.muted).child(`Root: ${resolved.root}`))
          .child(div().text_size(12).text_color(t.muted).child(`Change: ${resolved.change}`))
          .child(
            h_flex()
              .items_center()
              .gap(8)
              .child(
                div()
                  .id("task-graph-wiki-open")
                  .px(10)
                  .py(6)
                  .rounded(6)
                  .border_1()
                  .border_color(t.border)
                  .bg(t.surface)
                  .text_size(12)
                  .font_semibold()
                  .text_color(t.foreground)
                  .cursor_pointer()
                  .on_click(() =>
                    run("wiki.open", {
                      cwd: resolved.root,
                      change: resolved.change,
                      source: "workspace_block",
                    }),
                  )
                  .child("Design principles"),
              ),
          )
          .child(div().text_size(12).text_color(t.dim).child(WIKI_TOOLBAR_GUIDANCE))
          .child(
            div()
              .text_size(12)
              .text_color(t.dim)
              .child("On-demand task graph block ready for native WebView mounting (no daemon, no legacy fallback)."),
          )
      : v_flex()
          .gap(8)
          .child(div().text_size(13).font_semibold().text_color(t.blocked).child(resolved.code))
          .child(div().text_size(12).text_color(t.muted).child(resolved.message));

    return v_flex()
      .id("task-graph-block")
      .size_full()
      .p(16)
      .gap(12)
      .bg(t.background)
      .child(
        h_flex()
          .items_center()
          .gap(8)
          .child(div().text_size(14).font_semibold().text_color(t.foreground).child("Task graph"))
          .child(div().text_size(12).text_color(t.dim).child("read-only")),
      )
      .child(body);
  }
}
