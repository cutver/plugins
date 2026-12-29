# github-publish (Cutver Plugin)

Official Cutver plugin that automates GitHub release creation from the notes Cutver already rendered, plus release asset publishing.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk`.

## Features

- **Preflight Verification (`on_pre_bump`)**:
  - Validates `GITHUB_TOKEN` presence and repository reachability (`GET /repos/{owner}/{repo}` returning HTTP `200`).
  - Checks if the release tag (`v{version}`) already exists on GitHub to prevent duplicate tags or failed releases after local mutations.
  - Refuses to run when the plugin configuration is unreadable, malformed or carries an unknown key (`src/config.rs`), so nothing is mutated on the strength of a typo.
- **Protocol v1 Contract (`cutver-pdk` 0.3.0)**:
  - Rejects envelopes missing `protocol` or declaring a version other than `"1"`, and echoes `"protocol": "1"` on every JSON response.
  - Supports both `lifecycle.v1` (`on_pre_bump`, `on_pre_publish`, `on_pre_promote`, `on_post_release`) and `forge.v1` (`upsert_release`, `sync_notes`, `upload_asset`).
- **Two-Phase & Promotion Preflight (`on_pre_publish`, `on_pre_promote`)**:
  - `on_pre_publish`: resume-safe token and repository access check executed before tagging/pushing during `cutver release publish` (including two-phase `bump --defer-publish` -> `publish`). It intentionally skips remote tag collision checks so `--resume` succeeds after a tag has already been pushed.
  - `on_pre_promote`: validates token, repository access, and remote tag uniqueness before writing promotion changes.
- **Forge Capability (`forge.v1`)**:
  - `upsert_release`: creates a GitHub release when missing or patches only changed metadata (`name`, `body`, `draft`, `prerelease`) on an existing release; supports `dry_run` without mutating GitHub.
  - `sync_notes`: updates an existing release's notes when content differs after CRLF-to-LF normalization; reports `changed = false` when already in sync and fails with `ReleaseNotFound` if the tag has no release.
  - `upload_asset`: reads a workspace-relative or absolute asset path (rejecting empty paths and `..` traversal), verifies an optional SHA-256 digest before hitting GitHub, and handles conflicts via `replace` (delete then upload) or `skip`.
- **Release Notes from the Host (`on_post_release`)**:
  - Publishes the `notes` entry Cutver rendered from the project's changelog template, verbatim and heading included. The plugin never re-reads the working tree, so what the changelog says is exactly what the release says.
  - Fails closed with an explicit error when the host supplies no entry, instead of inventing a placeholder body. Cutver only renders an entry when `cutver.toml` declares `[changelog] path`.
  - `generate_release_notes = true` asks GitHub to generate the body from pull requests instead, for projects that keep no changelog.
- **SemVer Prerelease Detection & `make_latest`**:
  - Strips `+build` metadata before checking `-`, so `1.0.0+build-1` stays stable while `1.0.0-canary.1+build-2` marks `prerelease = true` and defaults `make_latest = "false"`.
  - Supports explicit `make_latest` (`"true"`, `"false"`, `"legacy"`) in `cutver.toml` or `GITHUB_PUBLISH_MAKE_LATEST` for custom channels and maintenance branches.
- **Deterministic Asset Globs, Checksums & `--resume` Idempotency**:
  - Expands `*`, `?`, and `**` deterministically in sorted order without extra crates, rejecting `..` traversal, empty globs, and duplicate asset basenames.
  - Calculates SHA-256 for every matched asset and attaches a GNU/BSD-compatible `checksums.txt` sidecar.
  - Reuses existing published releases (on HTTP `422`) or drafts when re-run under `cutver release publish --resume`, skipping assets already uploaded while keeping `checksums.txt` complete.
- **Dry-Run Support**:
  - Full simulation support with `cutver release bump --dry-run`: preflight validation runs without mutating any remote resources.

---

## Configuration

Add the plugin to `cutver.toml`:

```toml
[plugins.github-publish]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/github-publish-v0.4.0/github-publish.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["lifecycle.v1", "forge.v1"]
events = ["on_pre_bump", "on_pre_publish", "on_pre_promote", "on_post_release"]

[plugins.github-publish.permissions]
network = ["api.github.com", "uploads.github.com"]
env = ["GITHUB_TOKEN"]
# The workspace `cutver.toml` must be readable: that is where this block lives and
# where the plugin reads it. Cutver denies an ungranted path at runtime instead of
# warning, so a grant limited to "dist" breaks every release.
filesystem = ["cutver.toml", "dist"]

[plugins.github-publish.config]
# GitHub repository slug. If omitted, read from GITHUB_REPOSITORY environment variable.
repository = "owner/repo"

# Asset files or patterns to upload
assets = ["dist/*.tar.gz", "dist/*.zip"]

# Automatically compute SHA-256 and attach `checksums.txt` (default: true when assets are configured)
checksums = true

# Create release as draft for manual review before publishing (default: false)
draft = false

# Override prerelease flag (default: auto-detected from version string)
# prerelease = false

# Override GitHub `make_latest` ("true", "false", "legacy"; defaults to "false" for prereleases)
# make_latest = "false"

# Let GitHub generate the release body from pull requests when Cutver supplies no
# rendered entry (default: false)
generate_release_notes = false

# Release title template (default: "{tag}")
title_template = "Release {version}"

# Optional GitHub Discussion category to link with this release
# discussion_category_name = "Announcements"
```

### Configuration errors abort the release

Configuration is loaded at the start of `on_pre_bump` and again at the start of
`on_post_release`, and any problem aborts the invocation before a single release or asset
is created. `GITHUB_REPOSITORY` cannot paper over the failure: environment overrides are
applied on top of a configuration that already loaded successfully.

Reading that file is a capability, not a courtesy: the plugin reads its own block from
`<root_dir>/cutver.toml`, so `filesystem` in `[plugins.github-publish.permissions]` has to
include `cutver.toml`. Cutver denies an ungranted path at runtime instead of warning, so a
grant limited to `dist` breaks every release.

| Situation | Result |
| --- | --- |
| `cutver.toml` does not exist | defaults, then environment overrides |
| no `[plugins]`, `[plugins.github-publish]` or `config` key | defaults, then environment overrides |
| `plugins`, `plugins.github-publish` or `config` is present but not a table | error naming that key |
| the file cannot be read, or is not valid UTF-8 | error naming the file |
| the file is not valid TOML | error naming the file and the syntax position |
| a key has the wrong type, or a key is not recognised | error naming the key and the file |
| `changelog_path` is present | error pointing at `[changelog] path` in `cutver.toml` |

Unknown keys are rejected rather than ignored, so `checksum = true` (instead of
`checksums = true`) stops the release and names the offending key.

### Removed keys

`github-publish` 0.2.0 removed the `changelog_path` configuration key and the
`GITHUB_PUBLISH_CHANGELOG` environment variable. The plugin no longer reads a changelog
from the working tree: Cutver renders the entry for `[changelog] path` declared in
`cutver.toml` and passes it as `PostReleasePayload.notes`, which the plugin publishes
verbatim. A leftover `changelog_path` key now fails with a dedicated migration error
naming `[changelog] path`, not with a generic unknown-field message.

---

## Environment Variable Overrides

The plugin can also read configuration from standard CI environment variables declared in `permissions.env`:

| Environment Variable | Description |
| --- | --- |
| `GITHUB_TOKEN` or `GH_TOKEN` | GitHub personal access token or `GITHUB_TOKEN` secret. |
| `GITHUB_REPOSITORY` | Repository slug (`owner/repo`). |
| `GITHUB_PUBLISH_ASSETS` | Comma-separated list of asset paths. |
| `GITHUB_PUBLISH_CHECKSUMS` | Set to `"true"` or `"false"`. |
| `GITHUB_PUBLISH_DRAFT` | Set to `"true"` or `"false"`. |
| `GITHUB_PUBLISH_MAKE_LATEST` | Set to `"true"`, `"false"`, or `"legacy"` (invalid values fail closed). |
| `GITHUB_PUBLISH_TITLE` | Release title template. |

---

### Syncing release notes (`forge.v1`)

With `forge.v1` declared under `capabilities`, Cutver can synchronize rendered or edited release notes directly onto an existing GitHub release:

```bash
cutver release notes-sync --tag v1.3.0 --notes-file .github/releases/v1.3.0.md
```

---

## Building from Source

```bash
# Build wasm module
cargo build --release --target wasm32-wasip1 -p github-publish

# Run test suite
cargo test -p github-publish
```
