# Offline task graph assets

`scripts/task-graph-assets.mjs` assembles the offline page used by the task-graph
bundle. It copies `index.html`, `viewer.css` and `viewer.js`, copies the pure
contract from `defaults/mods/task-graph/contract.js` as `compute.js`, includes
the license files, and writes `manifest.json`.

The manifest pins `spec-viz` to revision
`173f2f4e27f3cd681efddf8d1a4c6d7a0e8f311e`, records compute API and snapshot
schema version 1, hashes `bun.lock`, records the asset builder version, and lists
the SHA-256 and byte length of every shipped asset.

Build and verify an asset directory with:

```sh
node scripts/task-graph-assets.mjs build /tmp/torcho-task-graph
node scripts/task-graph-assets.mjs verify /tmp/torcho-task-graph
```

`scripts/package` runs both commands before signing the app and verifies that
the package contains no Node or Bun runtime binary.
