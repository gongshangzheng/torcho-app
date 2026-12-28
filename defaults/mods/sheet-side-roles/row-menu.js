// The right-click menu on an agent row: a colour tag, its role badge,
// whether it is parked, how long an idle agent waits before it parks itself,
// and how to kill its terminal.
// Opens from the row with { roles: true, pane, address, terminalId, name, rest,
// parked, pinned, active, exited }, so it can act on the row it was opened from.

import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { closeOverlay, hc, openOverlay, props, run, setShared } from "herdr";
import { AGENT_COLORS, agentColor, toggleAgentColor } from "./agent-colors.js";
import { setLinkedParent } from "./links.js";
import { roleChip } from "./agents.js";
import { PARK_TIMEOUTS, park, parkTimeout, unpark } from "./park.js";
import { ROLES, roleOf } from "./roles-model.js";

const NONE = { word: "", label: "No role", letter: "–", color: "dim" };
const TERMINAL_ID_LABEL = "Torcho Terminal ID";
const icon = name => svg(`mods/workspace-chrome/${name}.svg`).size(14).flex_none();

export class RowMenu {
  constructor(options, cx) {
    this.options = options;
    const trimmed = typeof options.terminalId === "string" ? options.terminalId.trim() : "";
    this.terminalId = trimmed || null;
    this.copied = false;
    this.exited = Boolean(options.exited);
    // The row knows the role it settled on (pane name, terminal name, or being a
    // descendant), so the menu highlights that one.
    const current = options.roleLabel ? { label: options.roleLabel } : roleOf(options.name);
    // Helpers can change their role badge and colour, but cannot rename tabs,
    // reparent/detach from their parent, or park. Exited rows are strictly read-only.
    this.helper = Boolean(options.helper);
    // Built per render, so the auto-park row shows the value it just set.
    this.items = () => this.exited ? [] : [
      ...[...ROLES.map(role => ({ word: role.word, role })), { word: "", role: NONE }]
        .map(item => ({ ...item, kind: "role" })),
      ...(this.helper ? [] : [
        { kind: "separator" },
        ...this.renameTabItem(),
        this.nestItem(),
        ...this.independentItem(),
        { kind: "separator" },
        this.parkItem(),
        this.autoParkItem(),
      ]),
      { kind: "separator" },
      this.killItem(),
    ];
    this.at = Math.max(0, this.items().findIndex(item => item.kind === "role" && item.role.label === current?.label));
    this.focus = cx.focus_handle();
    this.focus.focus();
  }

  renameTabItem() {
    const { tab } = this.options;
    if (!tab) return [];
    return [{ kind: "rename-tab", id: "row-rename-tab", icon: "square-pen", label: "Rename tab…", action: () => {
      closeOverlay(props().overlay);
      run("tab.rename", { id: tab });
    } }];
  }

  // The core links a terminal to whoever ran `hc run`; the app's own tabs have no
  // parent, so nesting those is a choice the person makes here.
  nestItem() {
    const { address, candidates = [] } = this.options;
    return { kind: "nest", id: "row-nest", icon: "branch", label: "Nest under…", action: () => {
      openOverlay({ mod: "sheet-side-roles", kind: "popup", width: 260,
        height: Math.min(320, candidates.length * 31 + 16) || 60,
        props: { nest: true, address, candidates, parent: this.options.parent ?? null } });
    } };
  }

  independentItem() {
    const { parent, address } = this.options;
    if (!parent) return [];
    return [{ kind: "independent", id: "row-independent", icon: "minus", label: "Make independent", action: () => {
      setLinkedParent(address, "");
      closeOverlay(props().overlay);
    } }];
  }

  parkItem() {
    const { parked, active, pinned, address } = this.options;
    if (parked) return { kind: "park", id: "row-unpark", icon: "clock", label: "Move back to Idle", action: () => {
      unpark(address);
      closeOverlay(props().overlay);
    } };
    if (active) return { kind: "park", id: "row-park-disabled", icon: "archive", label: "Can't park while active", disabled: true };
    return { kind: "park", id: "row-park", icon: "archive", label: "Move to Parked", action: () => {
      if (pinned) run("terminal.pin", { terminal: address, pinned: false });
      park(address);
      closeOverlay(props().overlay);
    } };
  }

  // One row that cycles the timeout, so the menu stays short and applies at once.
  autoParkItem() {
    const timeout = parkTimeout();
    const next = PARK_TIMEOUTS[(PARK_TIMEOUTS.findIndex(option => option.min === timeout) + 1) % PARK_TIMEOUTS.length];
    const label = PARK_TIMEOUTS.find(option => option.min === timeout)?.label ?? "30 minutes";
    return { kind: "auto", icon: "archive", label: `Auto-park idle: ${label}`, action: () => setShared("agents.parkTimeoutMin", next.min) };
  }

  // Ends this row's terminal; without an address there is nothing to kill.
  killItem() {
    const address = typeof this.options.address === "string" && this.options.address.trim() ? this.options.address : null;
    if (!address) return { kind: "kill", id: "row-kill", icon: "x", label: "Kill", disabled: true };
    return { kind: "kill", id: "row-kill", icon: "x", label: "Kill", action: () => {
      closeOverlay(props().overlay);
      run("terminal.kill", { terminal: address });
    } };
  }

  // Update the torcho.role label so both regular rows and pane-less helpers reflect
  // the new badge; regular rows also keep the pane title prefix in sync.
  rename(word) {
    if (this.options.address) {
      Promise.resolve(hc(["label", this.options.address, `torcho.role=${word}`])).catch(() => {});
    }
    if (!this.helper && this.options.pane) {
      const rest = this.options.rest ?? "";
      run("pane.rename", { pane: this.options.pane, name: word ? `${word}${rest ? `: ${rest}` : ""}` : rest });
    }
    closeOverlay(props().overlay);
  }

  choose(index) {
    const item = this.items()[index];
    if (!item || item.kind === "separator" || item.disabled) return;
    if (item.kind === "role") this.rename(item.word);
    else item.action?.();
  }

  step(from, delta) {
    const items = this.items();
    if (!items.length) return from;
    for (let i = 1; i <= items.length; i++) {
      const at = (from + delta * i + items.length) % items.length;
      const item = items[at];
      if (item.kind !== "separator" && !item.disabled) return at;
    }
    return from;
  }

  terminalHeader(t) {
    return h_flex().id("agent-terminal-id").h(30).px(7).gap(6).flex_none().items_center()
      .child(div().flex_none().text_size(10.5).text_color(t.muted).child(TERMINAL_ID_LABEL))
      .child(div().id("agent-terminal-value").flex_1().min_w(0).truncate()
        .text_size(11.5).text_color(t.foreground).tooltip(this.terminalId).child(this.terminalId))
      .child(h_flex().id("agent-terminal-copy").size(22).flex_none().items_center().justify_center()
        .rounded(4).cursor_pointer()
        .text_color(this.copied ? t.done : t.muted)
        .hover(s => s.bg(t.hover).text_color(this.copied ? t.done : t.foreground))
        .tooltip(this.copied ? "Copied" : "Copy terminal ID")
        .on_click((_e, cx) => {
          cx.stop_propagation();
          cx.write_to_clipboard(this.terminalId);
          this.copied = true;
          cx.notify();
        })
        .child(icon(this.copied ? "check" : "files").size(12)));
  }

  // The tag colours on one line above the roles; the swatch an agent already
  // wears is checked, and clicking it again clears the tag.
  swatches(t) {
    const on = agentColor(this.options.address);
    return h_flex().id("agent-colors").h(31).px(4).gap(3).flex_none().items_center()
      .children(AGENT_COLORS.map(([token, label]) => h_flex().id(`agent-color-${token}`).size(22)
        .items_center().justify_center().rounded(4).tooltip(label).cursor_pointer()
        .hover(s => s.bg(t.hover))
        .on_click((_e, cx) => {
          cx.stop_propagation();
          toggleAgentColor(this.options.address, token);
          closeOverlay(props().overlay);
        })
        .child(h_flex().size(16).items_center().justify_center().rounded(3).bg(t[token] ?? t.accent)
          .when(on === token, el => el.child(icon("check").size(10).text_color(t.chrome))))));
  }

  // One row per item, or two role cells side by side: eight roles in one column
  // would make this menu taller than the list it acts on.
  entry(t, item, index, width) {
    const id = item.id ?? (item.role ? `agent-role-${item.role.letter}` : `agent-row-${item.kind}`);
    return h_flex().id(id).h(31).px(8).gap(7).rounded(7).flex_none().items_center()
      .when(width !== undefined, el => el.w(width))
      .text_color(item.disabled ? t.dim : t.foreground)
      .when(!item.disabled, el => el.cursor_pointer().hover(s => s.bg(t.hover)))
      .when(index === this.at, el => el.bg(t.selected))
      .on_click((_e, cx) => {
        if (item.disabled) return;
        this.at = index;
        this.choose(index);
        cx.notify();
      })
      .when(item.role, el => el.child(roleChip(t, item.role, null)))
      .when(!item.role, el => el.child(icon(item.icon).text_color(t.muted)))
      .child(div().flex_1().truncate().child(item.role?.label ?? item.label));
  }

  roleGrid(t, roles, items) {
    const rows = [];
    for (let i = 0; i < roles.length; i += 2) rows.push(roles.slice(i, i + 2));
    return v_flex().flex_none().gap(2).mt(1).children(rows.map(row => h_flex().gap(3)
      .children(row.map(item => this.entry(t, item, items.indexOf(item), 126)))));
  }

  render(t) {
    if (this.exited) {
      return v_flex().id("agent-row-menu").track_focus(this.focus).w_full().min_h(0).p(5).bg(t.popover).text_size(12.8)
        .on_key_down((e, cx) => {
          if (e.key !== "escape") return;
          closeOverlay(props().overlay);
          cx.stop_propagation();
          cx.notify();
        })
        .child(this.terminalId
          ? this.terminalHeader(t)
          : h_flex().id("agent-exited-readonly").h(30).px(8).flex_none().items_center()
            .text_size(11.5).text_color(t.dim).child("Exited (read-only)"));
    }
    const items = this.items();
    const roles = items.filter(item => item.kind === "role");
    const rest = items.filter(item => item.kind !== "role");
    return v_flex().id("agent-row-menu").track_focus(this.focus).w_full().min_h(0).p(5).bg(t.popover).text_size(12.8)
      .on_key_down((e, cx) => {
        if (e.key === "escape") closeOverlay(props().overlay);
        else if (e.key === "up") this.at = this.step(this.at, -1);
        else if (e.key === "down") this.at = this.step(this.at, 1);
        else if (e.key === "enter") this.choose(this.at);
        else return;
        cx.stop_propagation();
        cx.notify();
      })
      .when(Boolean(this.terminalId), el => el.child(this.terminalHeader(t)).child(div().mx(7).my(3).h(1).bg(t.border)))
      .child(this.swatches(t))
      .when(roles.length > 0, el => el.child(div().mx(7).my(3).h(1).bg(t.border)))
      .when(roles.length > 0, el => el.child(this.roleGrid(t, roles, items)))
      .children(rest.flatMap(item => item.kind === "separator"
        ? [div().mx(7).my(4).h(1).bg(t.border)]
        : [this.entry(t, item, items.indexOf(item))]));
  }
}
