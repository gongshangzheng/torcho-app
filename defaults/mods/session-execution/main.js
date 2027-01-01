// Independent Session execution page. It renders only the Core node.graph projection
// and forwards navigation intents to the native host.

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props, run, theme } from "herdr";
import {
  applyGraphResult,
  authorizeCrossWorktreeNavigation,
  dispatchSessionPageEvent,
  openSessionPage,
  openSessionPageFromViewer,
  researchOpenRequest,
  returnToViewer,
  selectBreadcrumb,
  switchViewRoot,
  validateResearchReference,
} from "./contract.js";

export default class SessionExecution extends View {
  init(_props, _cx) {
    this.closed = false;
    this.page = null;
    this.error = null;
    this.researchPlan = null;
    this.researchError = null;
    this.crossWorktree = null;
    this.crossWorktreeError = null;

    const rawProps = props() ?? {};
    const opened = openSessionPage(rawProps);
    if (!opened.ok) {
      this.error = opened;
      return;
    }
    this.page = opened.page;
    if (rawProps.viewRootNodeUuid != null) {
      this.page.view.viewRootNodeUuid = rawProps.viewRootNodeUuid;
      this.page.view.focusNodeUuid = rawProps.viewFocusNodeUuid ?? null;
    }
    if (rawProps.snapshot != null) {
      const applied = applyGraphResult(
        this.page,
        this.page.generation,
        rawProps.snapshot,
      );
      if (applied.ok) this.page = applied.page;
      else this.error = applied;
    }
    if (rawProps.pageState === "stale") {
      const stale = dispatchSessionPageEvent(this.page, { type: "connection_lost" });
      if (stale.ok) this.page = stale.page;
      if (rawProps.error != null) this.error = rawProps.error;
    } else if (rawProps.pageState === "error" && rawProps.error != null) {
      const failed = dispatchSessionPageEvent(this.page, {
        type: "load_failed",
        generation: this.page.generation,
        error: rawProps.error,
      });
      if (failed.ok) this.page = failed.page;
      else this.error = failed;
    }
    if (rawProps.researchReference != null) {
      const validated = validateResearchReference(
        rawProps.researchReference,
        rawProps.researchContext,
      );
      if (validated.ok) this.researchPlan = validated.plan;
      else this.researchError = validated;
    }
    if (rawProps.crossWorktreeRequest != null) {
      const authorized = authorizeCrossWorktreeNavigation(
        rawProps.crossWorktreeRequest,
        { authorizedWorktrees: rawProps.authorizedWorktrees ?? [] },
      );
      if (authorized.ok) this.crossWorktree = authorized.query;
      else this.crossWorktreeError = authorized;
    }
  }

  stateLabel() {
    if (!this.page) return "error";
    if (this.page.state === "stale") return "stale · non-live";
    return this.page.state;
  }

  switchRoot(nodeUuid) {
    if (!this.page) return;
    const result = switchViewRoot(this.page, nodeUuid);
    if (!result.ok) {
      this.error = result;
      return;
    }
    this.page = result.page;
    run("session_execution.switch_root", {
      pageId: this.page.identity.pageId,
      sessionRootNodeUuid: this.page.view.sessionRootNodeUuid,
      viewRootNodeUuid: this.page.view.viewRootNodeUuid,
      focusNodeUuid: this.page.view.focusNodeUuid,
      worktreeScope: this.page.view.worktreeScope,
    });
  }

  switchBreadcrumb(nodeUuid) {
    if (!this.page) return;
    const result = selectBreadcrumb(this.page, nodeUuid);
    if (!result.ok) {
      this.error = result;
      return;
    }
    this.page = result.page;
    run("session_execution.switch_root", {
      pageId: this.page.identity.pageId,
      sessionRootNodeUuid: this.page.view.sessionRootNodeUuid,
      viewRootNodeUuid: this.page.view.viewRootNodeUuid,
      focusNodeUuid: this.page.view.focusNodeUuid,
      worktreeScope: this.page.view.worktreeScope,
    });
  }

  openInViewer() {
    if (!this.page) return;
    const navigation = openSessionPageFromViewer(
      this.page.identity.pageId,
      `viewer-${this.page.identity.pageId}`,
    );
    if (navigation.ok) run(navigation.command, navigation.args);
    else this.error = navigation;
  }

  returnViewer() {
    if (!this.page) return;
    const rawProps = props() ?? {};
    const target = rawProps.viewerTarget ?? {
      view: "change",
      changeId: rawProps.changeId ?? "",
    };
    const navigation = returnToViewer(
      this.page.identity.pageId,
      target,
      `return-${this.page.identity.pageId}`,
    );
    if (navigation.ok) run(navigation.command, navigation.args);
    else this.error = navigation;
  }

  navigateCrossWorktree(request) {
    const rawProps = props() ?? {};
    const authorized = authorizeCrossWorktreeNavigation(request, {
      authorizedWorktrees: rawProps.authorizedWorktrees ?? [],
    });
    if (!authorized.ok) {
      this.crossWorktreeError = authorized;
      return;
    }
    this.crossWorktree = authorized.query;
    run("session_execution.navigate", {
      ...authorized.query,
      sourcePageId: this.page.identity.pageId,
      targetSessionId: rawProps.targetSessionId ?? this.page.identity.sessionId,
    });
  }

  openResearch() {
    if (!this.researchPlan) return;
    const rawProps = props() ?? {};
    const request = researchOpenRequest(
      this.researchPlan,
      rawProps,
      `research-${this.researchPlan.sourceUuid}-${this.researchPlan.targetUuid}`,
    );
    if (request.ok) run(request.command, request.args);
    else this.researchError = request;
  }

  errorPanel(t, error) {
    const code = error?.code ?? "projection_error";
    const message = error?.message ?? "The Session execution projection is unavailable.";
    return v_flex()
      .gap(6)
      .child(div().text_size(13).font_semibold().text_color(t.blocked).child(code))
      .child(div().text_size(12).text_color(t.muted).child(message))
      .when(Boolean(error?.hint), (el) =>
        el.child(div().text_size(11).text_color(t.dim).child(error.hint)),
      );
  }

  nodeRow(t, node) {
    const result = node.commandResult;
    const resultText = result
      ? [
          result.termination_reason != null ? `reason: ${result.termination_reason}` : null,
          result.exit_code != null ? `exit: ${result.exit_code}` : null,
        ]
          .filter(Boolean)
          .join(" · ")
      : "";
    return v_flex()
      .id(`session-node-${node.nodeUuid}`)
      .gap(2)
      .child(
        h_flex()
          .gap(8)
          .items_center()
          .child(div().text_size(11).text_color(t.dim).child(node.nodeKind))
          .child(div().text_size(11).text_color(t.muted).child(node.state))
          .child(div().flex_1().truncate().text_size(12).text_color(t.foreground).child(node.title || node.nodeUuid))
          .child(div().text_size(10).text_color(t.dim).child(node.nodeUuid.slice(0, 8)))
          .child(
            div()
              .id(`session-node-focus-${node.nodeUuid}`)
              .px(6)
              .py(2)
              .rounded(4)
              .bg(t.surface)
              .text_size(10)
              .text_color(t.foreground)
              .cursor_pointer()
              .on_click(() => this.switchRoot(node.nodeUuid))
              .child("Focus"),
          ),
      )
      .when(Boolean(resultText), (el) =>
        el.child(div().text_size(11).text_color(t.muted).child(resultText)),
      )
      .when(node.worktreeScopeKnown, (el) =>
        el.child(div().text_size(10).text_color(t.dim).child(`worktree: ${node.worktreeUuid}`)),
      );
  }

  render(_cx) {
    const t = theme();
    const page = this.page;
    if (!page) {
      return v_flex()
        .id("session-execution-page")
        .size_full()
        .p(16)
        .gap(12)
        .bg(t.background)
        .child(div().text_size(14).font_semibold().text_color(t.foreground).child("Session execution"))
        .child(this.errorPanel(t, this.error));
    }
    const model = page.snapshot?.model;
    const breadcrumb = model?.breadcrumb ?? [];
    const nodes = model?.nodes ?? [];
    const edges = model?.edges ?? [];
    const error = this.error ?? page.error;

    return v_flex()
      .id("session-execution-page")
      .size_full()
      .p(16)
      .gap(10)
      .bg(t.background)
      .child(
        h_flex()
          .items_center()
          .gap(8)
          .child(div().text_size(14).font_semibold().text_color(t.foreground).child("Session execution"))
          .child(div().text_size(11).text_color(t.dim).child(this.stateLabel()))
          .child(div().flex_1())
          .child(
            div()
              .id("session-return-viewer")
              .px(8)
              .py(3)
              .rounded(5)
              .border_1()
              .border_color(t.border)
              .bg(t.surface)
              .text_size(11)
              .text_color(t.foreground)
              .cursor_pointer()
              .on_click(() => this.returnViewer())
              .child("Return to viewer"),
          )
          .child(
            div()
              .id("session-open-viewer")
              .px(8)
              .py(3)
              .rounded(5)
              .border_1()
              .border_color(t.border)
              .bg(t.surface)
              .text_size(11)
              .text_color(t.foreground)
              .cursor_pointer()
              .on_click(() => this.openInViewer())
              .child("Open in viewer"),
          ),
      )
      .child(
        v_flex()
          .gap(2)
          .child(div().text_size(12).text_color(t.muted).child(`Root: ${page.view.sessionRootNodeUuid}`))
          .child(div().text_size(12).text_color(t.muted).child(`Worktree: ${page.view.worktreeScope}`))
          .child(div().text_size(11).text_color(t.dim).child(`View root: ${page.view.viewRootNodeUuid}`)),
      )
      .when(breadcrumb.length > 0, (el) =>
        el.child(
          h_flex()
            .gap(4)
            .children(
              breadcrumb.map((entry) =>
                div()
                  .id(`session-breadcrumb-${entry.nodeUuid}`)
                  .px(6)
                  .py(2)
                  .rounded(4)
                  .bg(t.surface)
                  .text_size(11)
                  .text_color(t.foreground)
                  .cursor_pointer()
                  .on_click(() => this.switchBreadcrumb(entry.nodeUuid))
                  .child(entry.title || entry.nodeUuid),
              ),
            ),
        ),
      )
      .when(Boolean(error), (el) => el.child(this.errorPanel(t, error)))
      .when(Boolean(this.crossWorktreeError), (el) =>
        el.child(this.errorPanel(t, this.crossWorktreeError)),
      )
      .when(Boolean(this.crossWorktree), (el) =>
        el.child(
          div()
            .id("session-cross-worktree-open")
            .px(8)
            .py(3)
            .rounded(5)
            .bg(t.surface)
            .text_size(11)
            .text_color(t.foreground)
            .cursor_pointer()
            .on_click(() => this.navigateCrossWorktree(this.crossWorktree))
            .child(`Open ${this.crossWorktree.targetWorktree} in a separate scope`),
        ),
      )
      .when(Boolean(this.researchError), (el) =>
        el.child(this.errorPanel(t, this.researchError)),
      )
      .when(Boolean(this.researchPlan), (el) =>
        el.child(
          div()
            .id("session-research-jump")
            .px(8)
            .py(3)
            .rounded(5)
            .bg(t.surface)
            .text_size(11)
            .text_color(t.foreground)
            .cursor_pointer()
            .on_click(() => this.openResearch())
            .child(`Open ${this.researchPlan.targetGraph} (${this.researchPlan.relationKind})`),
        ),
      )
      .child(
        v_flex()
          .gap(4)
          .when(nodes.length === 0, (el) =>
            el.child(div().text_size(12).text_color(t.dim).child("No visible execution nodes.")),
          )
          .children(nodes.map((node) => this.nodeRow(t, node))),
      )
      .when(edges.length > 0, (el) =>
        el.child(
          v_flex()
            .gap(2)
            .children(
              edges.map((edge) =>
                div()
                  .text_size(11)
                  .text_color(t.muted)
                  .child(
                    `${edge.fromNodeUuid} → ${edge.toNodeUuid} (${edge.kind}, ${edge.direction})`,
                  ),
              ),
            ),
        ),
      )
      .when(Boolean(model), (el) =>
        el.child(
          div()
            .text_size(10)
            .text_color(t.dim)
            .child(`Hidden cross-scope relations: ${model.hiddenCrossEdgeCount}`),
        ),
      );
  }
}
