// Read-only workspace task-graph block. It reads one change's tasks.org,
// computes the shared v1 snapshot, and refreshes when the file changes.

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props, readTextFile, run, theme, watchFolder, window } from "herdr";
import { WIKI_TOOLBAR_GUIDANCE, computeSnapshot, resolveTaskGraphProps } from "./contract.js";

function changePlatform() {
  const platform = window()?.platform;
  if (platform === "macos") return "darwin";
  if (platform === "windows") return "win32";
  return "linux";
}

function joinPath(root, relative) {
  const base = root.replace(/[\\/]$/, "");
  return `${base}/${relative}`;
}

function parentDir(path) {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return at < 0 ? path : path.slice(0, at);
}

function baseName(path) {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return at < 0 ? path : path.slice(at + 1);
}

function hasRelevantWatchChange(paths) {
  return paths.some((path) => typeof path === "string" && path.length > 0 && baseName(path) !== "decisions.yaml");
}

function errorText(error) {
  return error instanceof Error ? error.message : String(error);
}

export default class TaskGraph extends View {
  init(_props, cx) {
    this.closed = false;
    this.response = null;
    this.error = null;
    this.phase = "opening";
    this.sourcePath = null;
    const platform = changePlatform();
    const resolved = resolveTaskGraphProps(props(), platform);
    if (!resolved.ok) {
      this.propsError = resolved;
      this.phase = "error";
      return;
    }
    this.context = {
      root: resolved.root,
      change: resolved.change,
      platform,
      generation: 0,
      watch: null,
    };
    this.reload(cx);
  }

  current(context) {
    return !this.closed && this.context === context;
  }

  async readSource(context) {
    const candidates = [
      joinPath(context.root, `.torcho/tspec/changes/${context.change}/tasks.org`),
      joinPath(context.root, `tspec/changes/${context.change}/tasks.org`),
    ];
    let lastError = null;
    for (const path of candidates) {
      try {
        const text = await readTextFile(path);
        if (text !== null) return { path, text };
      } catch (error) {
        lastError = error;
      }
    }
    if (lastError) throw lastError;
    throw new Error(`No tasks.org under ${context.root} for change ${context.change}`);
  }

  async reload(cx) {
    const context = this.context;
    if (!this.current(context)) return;
    context.generation += 1;
    const generation = context.generation;
    this.phase = this.response ? "refreshing" : "opening";
    this.error = null;
    cx.notify();
    try {
      const source = await this.readSource(context);
      if (!this.current(context) || context.generation !== generation) return;
      const response = await computeSnapshot({
        apiVersion: 1,
        changeId: context.change,
        orgText: source.text,
        platform: context.platform,
      });
      if (!this.current(context) || context.generation !== generation) return;
      this.response = response;
      this.sourcePath = source.path;
      this.watchSource(context, cx);
      if (response.status === "error") {
        this.phase = "error";
        this.error = response.error;
      } else {
        this.phase = "ready";
      }
    } catch (error) {
      if (!this.current(context) || context.generation !== generation) return;
      this.phase = "error";
      this.error = { code: "read_failed", message: errorText(error) };
    }
    cx.notify();
  }

  watchSource(context, cx) {
    const dir = parentDir(this.sourcePath);
    if (context.watch?.dir === dir) return;
    context.watch?.pending?.cancel();
    const watch = { dir };
    context.watch = watch;
    cx.spawn(async (cx) => {
      while (this.context === context && context.watch === watch && !this.closed) {
        watch.pending = watchFolder(dir);
        try {
          const paths = await watch.pending;
          if (this.context !== context || context.watch !== watch || this.closed) return;
          if (hasRelevantWatchChange(paths)) await this.reload(cx);
        } catch {
          if (context.watch === watch) context.watch = null;
          return;
        }
      }
    });
  }

  async close(cx) {
    this.closed = true;
    const context = this.context;
    this.context = null;
    context?.watch?.pending?.cancel();
    if (context?.watch) context.watch = null;
  }

  statusColor(t, status) {
    if (status === "DONE") return t.done;
    if (status === "CANCELLED" || status === "ABORTED") return t.blocked;
    if (status === "DOING" || status === "VERIFY") return t.working;
    return t.muted;
  }

  phaseLabel() {
    if (this.phase === "opening") return "reading";
    if (this.phase === "refreshing") return "refreshing";
    if (this.phase === "error") return this.response?.status === "ready" ? "stale" : "error";
    return "ready";
  }

  errorPanel(t, cx, error) {
    const stale = this.response?.status === "ready";
    return v_flex()
      .gap(6)
      .child(div().text_size(13).font_semibold().text_color(t.blocked).child(error.code))
      .child(div().text_size(12).text_color(t.muted).child(error.message))
      .when(stale, (el) =>
        el.child(div().text_size(11).text_color(t.dim).child("Previous snapshot is stale.")),
      )
      .child(
        div()
          .id("task-graph-reload")
          .mt(4)
          .px(8)
          .py(3)
          .rounded(5)
          .bg(t.raised)
          .cursor_pointer()
          .text_size(12)
          .text_color(t.foreground)
          .hover((style) => style.bg(t.hover))
          .on_click((_, cx) => this.reload(cx))
          .child("Reload"),
      );
  }

  readyPanel(t) {
    const snapshot = this.response.snapshot;
    const diagnostics = this.response.diagnostics ?? [];
    const nodes = snapshot.nodes.map((node) =>
      h_flex()
        .gap(8)
        .items_center()
        .child(div().w(72).flex_none().text_size(11).text_color(this.statusColor(t, node.status)).child(node.status))
        .child(div().flex_1().min_w(0).truncate().text_size(12).text_color(t.foreground).child(node.title || node.id))
        .child(div().flex_none().text_size(10).text_color(t.dim).child(node.id.slice(0, 8))),
    );
    const edges = snapshot.edges.map((edge) =>
      div().text_size(11).text_color(t.muted).child(`${edge.from} → ${edge.to} (${edge.kind})`),
    );
    const notes = diagnostics.map((item) =>
      div().text_size(11).text_color(t.blocked).child(`${item.code}: ${item.message}`),
    );
    return v_flex()
      .gap(6)
      .child(div().text_size(12).text_color(t.muted).child(snapshot.change.title))
      .when(nodes.length === 0, (el) => el.child(div().text_size(12).text_color(t.dim).child("No tasks in this change.")))
      .when(nodes.length > 0, (el) => el.child(v_flex().gap(3).children(nodes)))
      .when(edges.length > 0, (el) => el.child(v_flex().gap(2).mt(4).children(edges)))
      .when(notes.length > 0, (el) => el.child(v_flex().gap(2).mt(4).children(notes)));
  }

  render(cx) {
    const t = theme();
    const resolved = this.context
      ? { ok: true, root: this.context.root, change: this.context.change }
      : this.propsError ?? resolveTaskGraphProps(props(), changePlatform());
    const location = resolved.ok ? { root: resolved.root, change: resolved.change } : null;
    let body = null;
    if (!resolved.ok) body = this.errorPanel(t, cx, resolved);
    else if (this.error) body = this.errorPanel(t, cx, this.error);
    else if (this.phase === "opening") body = div().text_size(12).text_color(t.muted).child("Reading tasks.org…");
    else if (this.response?.status === "empty") body = div().text_size(12).text_color(t.muted).child("No tasks in this change.");
    else if (this.response?.status === "ready") body = this.readyPanel(t);
    else body = div().text_size(12).text_color(t.muted).child("Waiting for tasks.org…");
    const content = v_flex().flex_1().min_h(0).gap(12);
    if (location) {
      content.child(
        v_flex()
          .gap(6)
          .child(div().text_size(12).text_color(t.muted).child(`Root: ${location.root}`))
          .child(div().text_size(12).text_color(t.muted).child(`Change: ${location.change}`))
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
                      cwd: location.root,
                      change: location.change,
                      source: "workspace_block",
                    }),
                  )
                  .child("Design principles"),
              ),
          )
          .child(div().text_size(12).text_color(t.dim).child(WIKI_TOOLBAR_GUIDANCE)),
      );
    }
    content.child(div().flex_1().min_h(0).overflow_y_scroll().child(body));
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
          .child(div().text_size(11).text_color(t.dim).child(this.phaseLabel()))
          .child(div().flex_1())
          .when(Boolean(location), (el) =>
            el.child(
              div()
                .max_w(420)
                .truncate()
                .text_size(11)
                .text_color(t.muted)
                .child(`${location.root} · ${location.change}`),
            ),
          ),
      )
      .child(content)
      .child(
        div()
          .text_size(10)
          .text_color(t.dim)
          .child(this.sourcePath ? `Read-only · ${this.sourcePath}` : "Read-only · tasks.org"),
      );
  }
}
