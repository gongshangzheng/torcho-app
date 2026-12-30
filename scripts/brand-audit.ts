export type BrandCategory = "technical" | "legacy" | "brand";

export interface SourceFile {
  path: string;
  text: string;
}

export interface BrandFinding {
  path: string;
  line: number;
  column: number;
  match: string;
  category: BrandCategory;
  rule: string;
}

export interface AuditReport {
  findings: BrandFinding[];
  violations: BrandFinding[];
  pending: BrandFinding[];
  approved: boolean;
  ok: boolean;
}

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const technicalRules: Array<[string, RegExp]> = [
  ["core binary", /\bherdr-core(?:\.exe)?\b/i],
  ["legacy app name", /\bherdr-app\b/],
  ["Rust crate", /\bherdr_shell\b/],
  ["environment variable", /\b(?:HERDR|HC)_[A-Z0-9_]+\b/],
  ["label or protocol key", /\bherdr\./],
  ["mod API name", /`herdr`|`["']herdr["']`/],
  ["internal herdr prefix", /(?:\\n|(?<![a-z]))herdr-[a-z0-9][a-z0-9-]*\b/i],
  ["internal legacy path", /\bherdr\d+\b/i],
  ["protocol token", /\bherdr-invite\b/i],
  ["crate name", /\bherdr-shell\b/],
  ["mod import", /\bfrom\s*(?:=\s*)?["']herdr["']/],
  ["mod API declaration", /\bherdr\.d\.ts\b/],
  ["shared setting", /(?:shared\(|setShared\()\s*["']herd\./],
  ["internal state key", /["']herd\.[a-zA-Z][a-zA-Z0-9_-]*["']/],
  ["internal exact module", /["']herdr["']/],
  ["internal identifier", /["']herd(?:[-"'][a-z0-9-]+)?["']|["']\.\/(?:pages\/)?herd\.js["']/],
  ["internal prefix", /(?<![a-z])herd-[a-z0-9$][a-z0-9$-]*/i],
  ["mod host module", /HostModule::new\(["']herdr["']\)|expect\(["']herdr module/],
  ["terminal identity", /TERM_PROGRAM["']?\s*:\s*["']herdr["']|["']TERM["']\s*:\s*["']herdr["']/],
  ["internal DOM id", /\.id\(["']herdr["']\)/],
  ["internal media alias", /format!\(["']herdr/],
  ["test identifier", /\bherdr_(?:test|issue|missing)[a-z0-9_]*\b/],
  ["legacy config path", /(?:~\/\.config\/herdr(?:-app)?|HERDR_APP_CONFIG_DIR|HERDR_APP_HOME)/],
  ["legacy worktree path", /~\/\.herdr\b/],
  ["external domain", /\b(?:cloud|media)\.herdr\.dev\b|\bherdr\.dev\b/],
  ["upstream repository", /\bherdrdev\/herdr-(?:app|core)\b/],
  ["ecosystem topic", /\bherdr-(?:layout|mod)\b/],
  ["legacy core bundle", /\bHerdr Core\.app\b/],
  ["legacy core path", /\/herdr-core\/(?:current|Herdr Core\.app)\b/],
];

const legacyRules: Array<[string, RegExp]> = [
  ["migration prompt", /\bComing from herdr\??\b/],
  ["migration source", /\b(?:herdr workspaces|from herdr)\b/],
];

function position(text: string, offset: number) {
  const lines = text.slice(0, offset).split("\n");
  return { line: lines.length, column: lines.at(-1)!.length + 1 };
}

function classify(source: SourceFile, text: string, offset: number, match: string, approved: boolean): BrandFinding {
  const contextStart = Math.max(0, offset - 120);
  const context = text.slice(contextStart, Math.min(text.length, offset + match.length + 120));
  const targetStart = offset - contextStart;
  const covers = (pattern: RegExp) => {
    for (const covered of context.matchAll(new RegExp(pattern.source, pattern.flags.includes("g") ? pattern.flags : `${pattern.flags}g`))) {
      if (covered.index === undefined) continue;
      if (covered.index <= targetStart && covered.index + covered[0].length >= targetStart + match.length) return true;
    }
    return false;
  };
  const location = position(text, offset);
  const approvedRules: Array<[string, RegExp]> = [
    ["upstream Apache attribution", /\bherdrdev\/herdr-app\b(?=[\s\S]{0,320}?\bApache-2\.0\b)/],
  ];
  for (const [rule, pattern] of approvedRules) {
    if (covers(pattern)) return { path: source.path, ...location, match, category: "legacy", rule };
  }
  const forbiddenRules: Array<[string, RegExp]> = [
    ["obsolete Core bundle path", /\.local\/share\/herdr-core(?:\/|$)/],
    ["obsolete Core bundle name", /\bHerdr Core\.app\b/],
  ];
  for (const [rule, pattern] of forbiddenRules) {
    if (covers(pattern)) return { path: source.path, ...location, match, category: "brand", rule };
  }
  for (const [rule, pattern] of technicalRules) {
    if (covers(pattern)) return { path: source.path, ...location, match, category: "technical", rule };
  }
  for (const [rule, pattern] of legacyRules) {
    if (covers(pattern)) return { path: source.path, ...location, match, category: "legacy", rule };
  }
  return { path: source.path, ...location, match, category: "brand", rule: approved ? "approved Torcho brand surface" : "unresolved brand surface" };
}

function literals(text: string, language: string) {
  const quotes = language === "rust" ? ['"'] : ['"', "'", "`"];
  const result: Array<{ text: string; offset: number }> = [];
  for (let index = 0; index < text.length;) {
    if (language === "rust" && /^r[#]*"/.test(text.slice(index, index + 8))) {
      const hashes = text.slice(index + 1).match(/^#+/)?.[0].length ?? 0;
      const opener = `r${"#".repeat(hashes)}"`;
      const closer = `"${"#".repeat(hashes)}`;
      const end = text.indexOf(closer, index + opener.length);
      const stop = end < 0 ? text.length : end + closer.length;
      result.push({ text: text.slice(index, stop), offset: index });
      index = stop;
      continue;
    }
    if (text.startsWith("//", index)) {
      index = text.indexOf("\n", index);
      if (index < 0) break;
      continue;
    }
    if (text.startsWith("/*", index)) {
      const end = text.indexOf("*/", index + 2);
      if (end < 0) break;
      index = end + 2;
      continue;
    }
    const quote = text[index];
    if (!quotes.includes(quote)) {
      index++;
      continue;
    }
    const start = index;
    index++;
    while (index < text.length) {
      if (text[index] === "\\" && quote !== "`") index += 2;
      else if (text[index] === quote) break;
      else if (text[index] === "\n" && quote !== "`") break;
      else index++;
    }
    index = Math.min(index + 1, text.length);
    result.push({ text: text.slice(start, index), offset: start });
  }
  return result;
}

function scanSource(source: SourceFile, approved: boolean): BrandFinding[] {
  const language = /\.rs$/.test(source.path) ? "rust" : "quoted";
  let text = source.text;
  if (language === "rust") {
    const inlineTests = text.match(/^(?:    #\[test\]|#\[gpui::test\])/m)?.index;
    const testModule = text.match(/^#\[cfg\(test\)\]\s*\nmod\s+/m)?.index;
    const testStart = [inlineTests, testModule].filter((index): index is number => index !== undefined).sort((a, b) => a - b)[0];
    if (testStart !== undefined) text = text.slice(0, testStart);
  }
  const segments = /\.(?:js|jsx|ts|tsx|rs|sh|ps1|json)$/.test(source.path)
    ? literals(text, language)
    : [{ text, offset: 0 }];
  const findings: BrandFinding[] = [];
  for (const segment of segments) {
    for (const match of segment.text.matchAll(/herd(?:r)?/gi)) {
      if (match.index === undefined) continue;
      const offset = segment.offset + match.index;
      findings.push(classify(source, text, offset, match[0], approved));
    }
  }
  return findings;
}

export function auditBrandSurfaces(sources: SourceFile[], approved = true): AuditReport {
  const findings = sources.flatMap((source) => scanSource(source, approved));
  const violations = findings.filter((finding) => finding.category === "brand");
  return {
    findings,
    violations,
    pending: approved ? [] : violations,
    approved,
    ok: violations.length === 0,
  };
}

export function reportJson(report: AuditReport) {
  return JSON.stringify(report, null, 2);
}

const auditExtensions = /\.(?:js|jsx|ts|tsx|rs|sh|ps1|json|md)$/;

function walkSources(directory: string, relative = ""): SourceFile[] {
  const sources: SourceFile[] = [];
  for (const entry of readdirSync(directory, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const path = join(directory, entry.name);
    const sourcePath = relative ? `${relative}/${entry.name}` : entry.name;
    if (entry.isDirectory()) sources.push(...walkSources(path, sourcePath));
    else if (entry.isFile() && auditExtensions.test(entry.name) && entry.name !== "herdr.d.ts") {
      sources.push({ path: sourcePath, text: readFileSync(path, "utf8") });
    }
  }
  return sources;
}

export function collectBrandSurfaces(repoRoot = fileURLToPath(new URL("../", import.meta.url))): SourceFile[] {
  const sources = walkSources(join(repoRoot, "defaults"), "defaults");
  sources.push(...walkSources(join(repoRoot, "docs"), "docs"));
  sources.push(...walkSources(join(repoRoot, "distribution"), "distribution"));
  sources.push(...walkSources(join(repoRoot, "src"), "src"));
  const extraPaths = ["README.md", "scripts/package", "scripts/install-macos"];
  for (const relative of extraPaths) {
    const path = join(repoRoot, relative);
    sources.push({ path: relative, text: readFileSync(path, "utf8") });
  }
  return sources;
}

export async function main() {
  const report = auditBrandSurfaces(collectBrandSurfaces());
  if (process.argv.includes("--json")) console.log(reportJson(report));
  else for (const finding of report.violations) console.error(`${finding.path}:${finding.line}:${finding.column}: ${finding.match} (${finding.rule})`);
  if (!report.ok) process.exitCode = 1;
}

if (import.meta.url === `file://${process.argv[1]}`) await main();
