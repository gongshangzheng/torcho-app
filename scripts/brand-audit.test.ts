import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";
import { auditBrandSurfaces, collectBrandSurfaces } from "./brand-audit.ts";

test("technical tags stay exempt and product titles fail", () => {
  const source = {
    path: "mod.js",
    text: [
      'const labels = { "herdr.launch": "pane" };',
      'const update = "HERDR_APP_NO_UPDATE";',
      'const title = "Herdr Desktop";',
    ].join("\n"),
  };
  const report = auditBrandSurfaces([source]);
  expect(report.findings.filter((finding) => finding.rule === "label or protocol key").map((finding) => finding.match)).toEqual(["herdr"]);
  expect(report.findings.filter((finding) => finding.rule === "environment variable").map((finding) => finding.match)).toEqual(["HERDR"]);
  expect(report.violations.map((finding) => finding.match)).toEqual(["Herdr"]);
  expect(report.violations[0].line).toBe(3);
  expect(report.ok).toBe(false);
});

test("an unapproved decision blocks legacy layout names", () => {
  const source = { path: "look.js", text: 'const LOOKS = { main: "Herdr", win98: "Herdr 98" };' };
  const blocked = auditBrandSurfaces([source], false);
  expect(blocked.pending.map((finding) => finding.match)).toEqual(["Herdr", "Herdr"]);
  expect(blocked.ok).toBe(false);
  expect(auditBrandSurfaces([source]).violations.map((finding) => finding.match)).toEqual(["Herdr", "Herdr"]);
});

test("approved surfaces pass while layout IDs remain exact", async () => {
  const report = auditBrandSurfaces(collectBrandSurfaces());
  expect(report.violations).toEqual([]);
  expect(report.pending).toEqual([]);
  expect(report.ok).toBe(true);

  const look = await readFile(new URL("../defaults/frame/settings/pages/look.js", import.meta.url), "utf8");
  expect(look).toContain('const LOOKS = { main: "Torcho Classic", terminals: "Terminals", win98: "Torcho 98", torcho: "Torcho" };');
});

test("brand cleanup preserves app and core contracts", async () => {
  const [api, guide, workspace, window, commands, labels, agents, core, packageScript, installShell, installPowerShell, uninstallPowerShell] = await Promise.all([
    readFile(new URL("../defaults/herdr.d.ts", import.meta.url), "utf8"),
    readFile(new URL("../defaults/AGENTS.md", import.meta.url), "utf8"),
    readFile(new URL("../Cargo.toml", import.meta.url), "utf8"),
    readFile(new URL("../src/window.rs", import.meta.url), "utf8"),
    readFile(new URL("../src/commands.rs", import.meta.url), "utf8"),
    readFile(new URL("../docs/labels.md", import.meta.url), "utf8"),
    readFile(new URL("../defaults/mods/sheet-side-roles/agents.js", import.meta.url), "utf8"),
    readFile(new URL("../src/core_bin.rs", import.meta.url), "utf8"),
    readFile(new URL("../scripts/package", import.meta.url), "utf8"),
    readFile(new URL("../distribution/install.sh", import.meta.url), "utf8"),
    readFile(new URL("../distribution/install.ps1", import.meta.url), "utf8"),
    readFile(new URL("../distribution/uninstall.ps1", import.meta.url), "utf8"),
  ]);
  const contracts = [api, guide, workspace, window, commands, labels, agents, core, packageScript, installShell, installPowerShell, uninstallPowerShell].join("\n");
  for (const invariant of [
    "herdr.space", "herdr.tab", "herdr.bg", "herdr.launch", "herdr.pinned", "herdr.right-click",
    'from "herdr"', "herdr.d.ts", "HERDR_APP_NO_UPDATE", "HC_INSTALL_DIR", "TORCHO_APP_CONFIG_DIR",
    "dev.torcho.app", "dev.herdr.core", "herdr-shell", "herdr-core",
  ]) expect(contracts).toContain(invariant);

  expect(packageScript).toContain("<key>CFBundleIdentifier</key><string>dev.torcho.app</string>");
  expect(packageScript).toContain("<key>CFBundleName</key><string>Torcho</string>");
  expect(packageScript).toContain("<key>CFBundleDisplayName</key><string>Torcho</string>");
  expect(packageScript).toContain('cp "$bin/torcho-app.exe" distribution/uninstall.ps1 "$dir/"');
  expect(installShell).toContain('if [ ! -e "$bin/herdr-core" ]');
  expect(installShell).toContain("$HOME/.local/share/torcho-core/current/Contents/MacOS/herdr-core");
  expect(installShell).toContain('fail() { say "torcho: $*" >&2; exit 1; }');
  expect(installPowerShell).toContain('function Fail($why) { throw "torcho: $why" }');
  expect(installPowerShell).toContain('"Torcho.lnk"');
  expect(uninstallPowerShell).toContain("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Torcho");
  expect(uninstallPowerShell).toContain("$key.SetValue('DisplayName', 'Torcho')");
  expect(uninstallPowerShell).toContain("'Torcho.lnk'");

  const mods = await readFile(new URL("../src/mods.rs", import.meta.url), "utf8");
  expect(mods).toContain('config_dir(std::env::var_os("TORCHO_APP_CONFIG_DIR")');
  expect(mods).not.toMatch(/var(?:_os)?\("HERDR_APP_CONFIG_DIR"\)/);
});
