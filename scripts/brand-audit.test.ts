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

test("migration and upstream attribution are exact allowlist exemptions", () => {
  const report = auditBrandSurfaces([
    { path: "welcome.js", text: 'const title = "Coming from herdr?";' },
    { path: "README.md", text: "torcho-app is a fork of herdrdev/herdr-app, distributed under the Apache-2.0 license." },
    { path: "settings.js", text: 'const title = "Herdr Desktop";' },
  ]);
  const byRule = Object.groupBy(report.findings, (finding) => finding.rule);
  expect(byRule["migration prompt"]?.map((finding) => finding.category)).toEqual(["legacy"]);
  expect(byRule["upstream Apache attribution"]).toHaveLength(2);
  expect(byRule["upstream Apache attribution"]?.every((finding) => finding.category === "legacy")).toBe(true);
  expect(report.violations.map((finding) => [finding.match, finding.category])).toEqual([["Herdr", "brand"]]);
});

test("the macOS Core bundle path baseline rejects herdr-core and accepts torcho-core", () => {
  const rejected = auditBrandSurfaces([
    { path: "core.js", text: 'const path = "$HOME/.local/share/herdr-core/current/Contents/MacOS";' },
    { path: "core.js", text: 'const name = "Herdr Core.app";' },
  ]);
  expect(rejected.violations.map((finding) => finding.rule)).toEqual([
    "obsolete Core bundle path",
    "obsolete Core bundle name",
  ]);

  const allowed = auditBrandSurfaces([
    { path: "core.js", text: 'const path = "$HOME/.local/share/torcho-core/current/Contents/MacOS/herdr-core";' },
  ]);
  expect(allowed.violations).toEqual([]);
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
  const [api, guide, workspace, window, commands, labels, agents, core, security, packageScript, installShell, installPowerShell, uninstallPowerShell] = await Promise.all([
    readFile(new URL("../defaults/herdr.d.ts", import.meta.url), "utf8"),
    readFile(new URL("../defaults/AGENTS.md", import.meta.url), "utf8"),
    readFile(new URL("../Cargo.toml", import.meta.url), "utf8"),
    readFile(new URL("../src/window.rs", import.meta.url), "utf8"),
    readFile(new URL("../src/commands.rs", import.meta.url), "utf8"),
    readFile(new URL("../docs/labels.md", import.meta.url), "utf8"),
    readFile(new URL("../defaults/mods/sheet-side-roles/agents.js", import.meta.url), "utf8"),
    readFile(new URL("../src/core_bin.rs", import.meta.url), "utf8"),
    readFile(new URL("../docs/security.md", import.meta.url), "utf8"),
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
  expect(packageScript).toContain("<key>NSMicrophoneUsageDescription</key><string>Terminal programs running in Torcho can use the microphone");
  expect(packageScript).toContain("<key>NSCameraUsageDescription</key><string>Terminal programs running in Torcho can use the camera");
  expect(packageScript).toContain("<key>NSAppleEventsUsageDescription</key><string>Terminal programs running in Torcho can use AppleScript");
  expect(packageScript).toContain('cp "$bin/torcho-app.exe" distribution/uninstall.ps1 "$dir/"');
  expect(installShell).toContain('if [ ! -e "$bin/herdr-core" ]');
  expect(installShell).toContain("$HOME/.local/share/torcho-core/current/Contents/MacOS/herdr-core");
  expect(installShell).toContain('fail() { say "torcho: $*" >&2; exit 1; }');
  expect(installShell).not.toContain(".local/share/herdr-core");
  expect(installPowerShell).toContain('function Fail($why) { throw "torcho: $why" }');
  expect(installPowerShell).toContain('"Torcho.lnk"');
  expect(uninstallPowerShell).toContain("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Torcho");
  expect(uninstallPowerShell).toContain("$key.SetValue('DisplayName', 'Torcho')");
  expect(uninstallPowerShell).toContain("$key.SetValue('Publisher', 'Torcho, Inc.')");
  expect(uninstallPowerShell).toContain("Join-Path $Destination 'torcho-app.exe'");
  expect(uninstallPowerShell).toContain("WindowsPowerShell\\v1.0\\powershell.exe");
  expect(uninstallPowerShell).toContain("-NoProfile -NonInteractive -ExecutionPolicy Bypass -File");
  expect(uninstallPowerShell).toContain("$key.SetValue('QuietUninstallString', $uninstall + ' -Quiet')");
  expect(uninstallPowerShell).toContain("'Torcho.lnk'");
  expect(uninstallPowerShell).toContain('Could not uninstall Torcho:');
  expect(installShell).toContain("Name=Torcho");
  expect(installShell).toContain("Icon=torcho-app");
  expect(installShell).toContain("StartupWMClass=torcho-app");
  expect(installShell).toContain("Exec=$bin/torcho-app");
  const installMacos = await readFile(new URL("../scripts/install-macos", import.meta.url), "utf8");
  for (const snippet of [
    'app="$HOME/Applications/Torcho.app"',
    "<key>CFBundleExecutable</key><string>torcho-app</string>",
    "<key>CFBundleIdentifier</key><string>dev.torcho.app</string>",
    "<key>CFBundleName</key><string>Torcho</string>",
    "<key>CFBundleDisplayName</key><string>Torcho</string>",
    "<key>NSMicrophoneUsageDescription</key><string>Terminal programs running in Torcho",
    "<key>NSCameraUsageDescription</key><string>Terminal programs running in Torcho",
    "<key>NSAppleEventsUsageDescription</key><string>Terminal programs running in Torcho",
  ]) expect(installMacos).toContain(snippet);
  expect(packageScript).toContain("HERDR_APP_RELEASE=https://github.com/gongshangzheng/torcho-app");
  expect(packageScript).not.toContain("in-app updates and telemetry stay off");
  const readme = await readFile(new URL("../README.md", import.meta.url), "utf8");
  expect(readme).toContain("HERDR_APP_RELEASE=https://github.com/gongshangzheng/torcho-app");
  expect(readme).toContain("enable in-app updates by setting `HERDR_APP_RELEASE=https://github.com/gongshangzheng/torcho-app` in `scripts/package`");
  expect(security).toContain("https://github.com/gongshangzheng/torcho-core");
  expect(security).not.toContain("https://github.com/herdrdev/herdr-core");

  const mods = await readFile(new URL("../src/mods.rs", import.meta.url), "utf8");
  expect(mods).toContain('config_dir(std::env::var_os("TORCHO_APP_CONFIG_DIR")');
  expect(mods).not.toMatch(/var(?:_os)?\("HERDR_APP_CONFIG_DIR"\)/);

  const testStart = core.indexOf("#[cfg(test)]");
  expect(testStart).toBeGreaterThan(0);
  const productionCore = core.slice(0, testStart);
  expect(productionCore).toContain(".local/share/torcho-core/current");
  expect(productionCore).not.toContain(".local/share/herdr-core");
});
