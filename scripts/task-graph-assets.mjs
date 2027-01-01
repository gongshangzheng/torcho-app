import { createHash } from "node:crypto";
import { lstat, mkdir, readFile, readdir, realpath, writeFile } from "node:fs/promises";
import { basename, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repoRoot = fileURLToPath(new URL("../", import.meta.url));
const sourceDir = join(repoRoot, "assets/task-graph");
const manifestName = "manifest.json";
const computeSource = "defaults/mods/task-graph/contract.js";
const runtimeExtensions = new Set([".html", ".css", ".js", ".mjs"]);
const runtimeBinaries = /^(?:node|nodejs|node\.exe|nodejs\.exe|bun|bun\.exe)$/i;
const externalReferenceRules = [
  [/(?:https?|wss?):\/\//i, "external URL"],
  [/(?:src|href)\s*=\s*["']\/\//i, "protocol-relative URL"],
  [/(?:src|href)\s*=\s*["']\/[^/]/i, "absolute URL"],
  [/(?:import|url)\s*\(\s*["']\/[^/]/i, "absolute URL"],
  [/@import\s+(?:url\()?\s*["']\/[^/]/i, "absolute URL"],
  [/\bfetch\s*\(/i, "network API"],
  [/\bXMLHttpRequest\b/i, "network API"],
  [/\bWebSocket\b/i, "network API"],
  [/\bEventSource\b/i, "network API"],
  [/\bimportScripts\s*\(/i, "network API"],
  [/\bnavigator\.sendBeacon\s*\(/i, "network API"],
];

function comparePaths(left, right) {
  return left < right ? -1 : left > right ? 1 : 0;
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function requiredObject(value, label) {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${label} must be an object`);
  }
  return value;
}

function requiredString(value, label) {
  if (typeof value !== "string" || value.length === 0) {
    throw new Error(`${label} must be a non-empty string`);
  }
  return value;
}

function requiredInteger(value, label) {
  if (!Number.isInteger(value) || value < 0) {
    throw new Error(`${label} must be a non-negative integer`);
  }
  return value;
}

function assertSafeRelative(assetPath, label = "asset path") {
  requiredString(assetPath, label);
  if (assetPath.includes("\\") || assetPath.startsWith("/") || /^[A-Za-z]:/.test(assetPath)) {
    throw new Error(`${label} escapes the asset root: ${assetPath}`);
  }
  const segments = assetPath.split("/");
  if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) {
    throw new Error(`${label} escapes the asset root: ${assetPath}`);
  }
}

async function readRegularFile(path) {
  const info = await lstat(path);
  if (info.isSymbolicLink()) throw new Error(`symbolic links are not allowed: ${path}`);
  if (!info.isFile()) throw new Error(`expected a regular file: ${path}`);
  return readFile(path);
}

async function readJson(path) {
  return JSON.parse((await readRegularFile(path)).toString("utf8"));
}

function assertNoExternalReferences(text, assetPath) {
  for (const [pattern, reason] of externalReferenceRules) {
    if (pattern.test(text)) throw new Error(`${assetPath} contains ${reason}`);
  }
}

function assertNoRuntimeBinaries(paths) {
  for (const path of paths) {
    const name = basename(path);
    if (runtimeBinaries.test(name)) throw new Error(`package contains a Node or Bun runtime binary: ${path}`);
    if (path.split("/").includes("node_modules")) throw new Error(`package contains Node modules: ${path}`);
  }
}

function validateProvenance(value) {
  const provenance = requiredObject(value, "provenance");
  if (provenance.formatVersion !== 1) throw new Error("provenance.formatVersion must be 1");
  const entry = requiredString(provenance.entry, "provenance.entry");
  assertSafeRelative(entry, "provenance.entry");
  const specViz = requiredObject(provenance.specViz, "provenance.specViz");
  requiredString(specViz.name, "provenance.specViz.name");
  requiredString(specViz.version, "provenance.specViz.version");
  if (!/^[0-9a-f]{40}$/.test(requiredString(specViz.revision, "provenance.specViz.revision"))) {
    throw new Error("provenance.specViz.revision must be a 40-character lowercase commit id");
  }
  requiredString(specViz.license, "provenance.specViz.license");
  const compute = requiredObject(provenance.compute, "provenance.compute");
  if (requiredString(compute.source, "provenance.compute.source") !== computeSource) {
    throw new Error(`provenance.compute.source must be ${computeSource}`);
  }
  if (requiredString(compute.output, "provenance.compute.output") !== "compute.js") {
    throw new Error("provenance.compute.output must be compute.js");
  }
  if (compute.apiVersion !== 1) throw new Error("provenance.compute.apiVersion must be 1");
  if (compute.snapshotSchemaVersion !== 1) throw new Error("provenance.compute.snapshotSchemaVersion must be 1");
  if (!Array.isArray(provenance.licenses) || provenance.licenses.length === 0) {
    throw new Error("provenance.licenses must list at least one license");
  }
  const licenses = provenance.licenses.map((license, index) => {
    const item = requiredObject(license, `provenance.licenses[${index}]`);
    const output = requiredString(item.output, `provenance.licenses[${index}].output`);
    assertSafeRelative(output, `provenance.licenses[${index}].output`);
    return {
      name: requiredString(item.name, `provenance.licenses[${index}].name`),
      spdx: requiredString(item.spdx, `provenance.licenses[${index}].spdx`),
      path: output,
    };
  });
  return { formatVersion: provenance.formatVersion, entry, specViz, compute, licenses };
}

async function prepareEmptyOutput(outDir) {
  try {
    const info = await lstat(outDir);
    if (info.isSymbolicLink() || !info.isDirectory()) throw new Error(`output must be a directory: ${outDir}`);
    if ((await readdir(outDir)).length > 0) throw new Error(`output directory is not empty: ${outDir}`);
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
  await mkdir(outDir, { recursive: true });
}

function buildTool() {
  if (process.versions.bun) return { tool: "bun", version: process.versions.bun };
  return { tool: "node", version: process.versions.node };
}

export async function buildTaskGraphAssets(outDir, options = {}) {
  const repository = options.repoRoot ?? repoRoot;
  const source = options.sourceDir ?? join(repository, "assets/task-graph");
  const provenance = validateProvenance(await readJson(join(source, "provenance.json")));
  const inputs = [
    { path: "index.html", source: join(source, "index.html") },
    { path: "viewer.css", source: join(source, "viewer.css") },
    { path: "viewer.js", source: join(source, "viewer.js") },
    { path: provenance.compute.output, source: join(repository, provenance.compute.source) },
    { path: "LICENSE", source: join(repository, "LICENSE") },
    { path: "THIRD-PARTY-NOTICES-task-graph.txt", source: join(source, "SPEC-VIZ-NOTICE.txt") },
  ].sort((left, right) => comparePaths(left.path, right.path));
  const assets = [];
  const contents = new Map();
  for (const input of inputs) {
    assertSafeRelative(input.path);
    const bytes = await readRegularFile(input.source);
    if (runtimeExtensions.has(input.path.slice(input.path.lastIndexOf(".")))) {
      assertNoExternalReferences(bytes.toString("utf8"), input.path);
    }
    contents.set(input.path, bytes);
    assets.push({ path: input.path, sha256: sha256(bytes), bytes: bytes.length });
  }
  if (!assets.some((asset) => asset.path === provenance.entry)) {
    throw new Error(`manifest entry is not a shipped asset: ${provenance.entry}`);
  }
  const licensePaths = new Set(provenance.licenses.map((license) => license.path));
  for (const licensePath of licensePaths) {
    if (!assets.some((asset) => asset.path === licensePath)) {
      throw new Error(`license file is not a shipped asset: ${licensePath}`);
    }
  }
  const lockfilePath = options.lockfilePath ?? join(repository, "bun.lock");
  const lockfile = await readRegularFile(lockfilePath);
  const computeAsset = assets.find((asset) => asset.path === provenance.compute.output);
  const manifest = {
    formatVersion: provenance.formatVersion,
    entry: provenance.entry,
    specViz: provenance.specViz,
    compute: {
      source: provenance.compute.source,
      output: provenance.compute.output,
      revision: `sha256:${computeAsset.sha256}`,
      apiVersion: provenance.compute.apiVersion,
      snapshotSchemaVersion: provenance.compute.snapshotSchemaVersion,
    },
    build: {
      ...buildTool(),
      lockfile: "bun.lock",
      lockfileSha256: sha256(lockfile),
    },
    licenses: provenance.licenses,
    assets,
  };
  await prepareEmptyOutput(outDir);
  for (const [assetPath, bytes] of contents) await writeFile(join(outDir, assetPath), bytes);
  await writeFile(join(outDir, manifestName), `${JSON.stringify(manifest, null, 2)}\n`);
  return verifyTaskGraphAssets(outDir);
}

function validateManifest(value) {
  const manifest = requiredObject(value, "manifest");
  if (manifest.formatVersion !== 1) throw new Error("manifest.formatVersion must be 1");
  const entry = requiredString(manifest.entry, "manifest.entry");
  assertSafeRelative(entry, "manifest.entry");
  if (entry === manifestName) throw new Error("manifest.entry uses the reserved manifest name");
  const specViz = requiredObject(manifest.specViz, "manifest.specViz");
  requiredString(specViz.name, "manifest.specViz.name");
  requiredString(specViz.version, "manifest.specViz.version");
  if (!/^[0-9a-f]{40}$/.test(requiredString(specViz.revision, "manifest.specViz.revision"))) {
    throw new Error("manifest.specViz.revision must be a 40-character lowercase commit id");
  }
  requiredString(specViz.license, "manifest.specViz.license");
  const compute = requiredObject(manifest.compute, "manifest.compute");
  requiredString(compute.source, "manifest.compute.source");
  requiredString(compute.output, "manifest.compute.output");
  if (!/^sha256:[0-9a-f]{64}$/.test(requiredString(compute.revision, "manifest.compute.revision"))) {
    throw new Error("manifest.compute.revision must be a SHA-256 revision");
  }
  if (compute.apiVersion !== 1) throw new Error("manifest.compute.apiVersion must be 1");
  if (compute.snapshotSchemaVersion !== 1) throw new Error("manifest.compute.snapshotSchemaVersion must be 1");
  const build = requiredObject(manifest.build, "manifest.build");
  if (!["node", "bun"].includes(requiredString(build.tool, "manifest.build.tool"))) {
    throw new Error("manifest.build.tool must name node or bun");
  }
  requiredString(build.version, "manifest.build.version");
  if (requiredString(build.lockfile, "manifest.build.lockfile") !== "bun.lock") {
    throw new Error("manifest.build.lockfile must be bun.lock");
  }
  if (!/^[0-9a-f]{64}$/.test(requiredString(build.lockfileSha256, "manifest.build.lockfileSha256"))) {
    throw new Error("manifest.build.lockfileSha256 must be a SHA-256 digest");
  }
  if (!Array.isArray(manifest.licenses) || manifest.licenses.length === 0) {
    throw new Error("manifest.licenses must list at least one license");
  }
  const licenses = manifest.licenses.map((license, index) => {
    const item = requiredObject(license, `manifest.licenses[${index}]`);
    const path = requiredString(item.path, `manifest.licenses[${index}].path`);
    assertSafeRelative(path, `manifest.licenses[${index}].path`);
    if (path === manifestName) throw new Error(`manifest.licenses[${index}].path uses the reserved manifest name`);
    return {
      name: requiredString(item.name, `manifest.licenses[${index}].name`),
      spdx: requiredString(item.spdx, `manifest.licenses[${index}].spdx`),
      path,
    };
  });
  if (!Array.isArray(manifest.assets) || manifest.assets.length === 0) {
    throw new Error("manifest.assets must list at least one asset");
  }
  const assets = manifest.assets.map((asset, index) => {
    const item = requiredObject(asset, `manifest.assets[${index}]`);
    const path = requiredString(item.path, `manifest.assets[${index}].path`);
    assertSafeRelative(path, `manifest.assets[${index}].path`);
    if (path === manifestName) throw new Error(`manifest.assets[${index}].path uses the reserved manifest name`);
    if (!/^[0-9a-f]{64}$/.test(requiredString(item.sha256, `manifest.assets[${index}].sha256`))) {
      throw new Error(`manifest.assets[${index}].sha256 must be a SHA-256 digest`);
    }
    return { path, sha256: item.sha256, bytes: requiredInteger(item.bytes, `manifest.assets[${index}].bytes`) };
  });
  return { manifest, entry, licenses, assets };
}

async function walkFiles(root, current = "") {
  const files = [];
  const entries = await readdir(join(root, current), { withFileTypes: true });
  for (const entry of entries.sort((left, right) => comparePaths(left.name, right.name))) {
    const child = current ? `${current}/${entry.name}` : entry.name;
    assertSafeRelative(child, "package path");
    const path = join(root, child);
    const info = await lstat(path);
    if (info.isSymbolicLink()) throw new Error(`symbolic links are not allowed: ${child}`);
    if (info.isDirectory()) files.push(...(await walkFiles(root, child)));
    else if (info.isFile()) files.push(child);
    else throw new Error(`unsupported file type: ${child}`);
  }
  return files;
}

export async function verifyTaskGraphAssets(outDir) {
  const root = await realpath(outDir);
  const manifestFile = join(root, manifestName);
  const { manifest, entry, licenses, assets } = validateManifest(await readJson(manifestFile));
  const assetPaths = new Set();
  for (const asset of assets) {
    if (assetPaths.has(asset.path)) throw new Error(`manifest contains a duplicate asset: ${asset.path}`);
    assetPaths.add(asset.path);
  }
  if (!assetPaths.has(entry)) throw new Error(`manifest entry is missing from assets: ${entry}`);
  for (const license of licenses) {
    if (!assetPaths.has(license.path)) throw new Error(`manifest license is missing from assets: ${license.path}`);
  }
  const actual = (await walkFiles(root)).filter((path) => path !== manifestName);
  const actualPaths = new Set(actual);
  for (const assetPath of assetPaths) {
    if (!actualPaths.has(assetPath)) throw new Error(`missing asset: ${assetPath}`);
  }
  for (const actualPath of actualPaths) {
    if (!assetPaths.has(actualPath)) throw new Error(`extra asset is not in the manifest: ${actualPath}`);
  }
  for (const asset of assets) {
    const file = join(root, asset.path);
    const info = await lstat(file);
    if (info.isSymbolicLink() || !info.isFile()) throw new Error(`asset escapes the root or is not a file: ${asset.path}`);
    if (relative(root, await realpath(file)).split(sep).includes("..")) {
      throw new Error(`asset escapes the root: ${asset.path}`);
    }
    const bytes = await readRegularFile(file);
    if (bytes.length !== asset.bytes) throw new Error(`size mismatch for ${asset.path}`);
    if (sha256(bytes) !== asset.sha256) throw new Error(`hash mismatch for ${asset.path}`);
    if (runtimeExtensions.has(asset.path.slice(asset.path.lastIndexOf(".")))) {
      assertNoExternalReferences(bytes.toString("utf8"), asset.path);
    }
  }
  assertNoRuntimeBinaries(actual);
  return manifest;
}

export async function verifyTaskGraphPackage(packageDir, assetDir) {
  const packageRoot = await realpath(packageDir);
  const assetsRoot = await realpath(assetDir);
  if (!assetsRoot.startsWith(`${packageRoot}${sep}`)) throw new Error("asset directory is outside the package");
  const packageFiles = await walkFiles(packageRoot);
  assertNoRuntimeBinaries(packageFiles);
  return verifyTaskGraphAssets(assetsRoot);
}

async function main() {
  const [command, target, reference] = process.argv.slice(2);
  if (command === "build" && target) {
    const manifest = await buildTaskGraphAssets(resolve(target));
    console.log(`built ${manifest.assets.length} task-graph assets at ${resolve(target)}`);
    return;
  }
  if (command === "verify" && target) {
    const manifest = await verifyTaskGraphAssets(resolve(target));
    console.log(`verified ${manifest.assets.length} task-graph assets at ${resolve(target)}`);
    return;
  }
  if (command === "verify-package" && target && reference) {
    const manifest = await verifyTaskGraphPackage(resolve(target), resolve(reference));
    console.log(`verified package ${resolve(target)} with ${manifest.assets.length} task-graph assets`);
    return;
  }
  throw new Error(
    "usage: task-graph-assets.mjs build <dir> | verify <dir> | verify-package <package-dir> <asset-dir>",
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch((error) => {
    console.error(`task-graph-assets: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}
