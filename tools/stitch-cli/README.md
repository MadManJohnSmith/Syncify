# Stitch CLI (Pinned Lockfile)

This directory pins `@google/stitch` and its transitive dependencies with SHA-512
integrity hashes in `tools/stitch-cli/package-lock.json` for
`.github/workflows/stitch-context.yml`.

## Updating `@google/stitch`

Version bumps must go through pull request review so lockfile diffs and integrity
hashes are audited before running in CI:

```bash
npm --prefix tools/stitch-cli install --save-exact --package-lock-only --ignore-scripts @google/stitch@<version>
npm --prefix tools/stitch-cli ci --ignore-scripts
./tools/stitch-cli/node_modules/.bin/stitch enable loop
STITCH_BIN="$PWD/tools/stitch-cli/node_modules/.bin/stitch" python3 tools/stitch-context-sync.py --validate-schema
```

Confirm `tools/stitch-cli/package.json` keeps an exact semver version (no `^` or `~`)
and commit both `tools/stitch-cli/package.json` and `tools/stitch-cli/package-lock.json`.
