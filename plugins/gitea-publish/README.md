# gitea-publish (Cutver Plugin)

Official Cutver plugin that creates and updates releases and uploads release assets on
Gitea, Forgejo, and Codeberg via REST API v1.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk` `0.3.0`.

## Capabilities

- **`lifecycle.v1`**
  - `on_pre_bump`: verifies authentication token, API base URL, repository access (`GET /repos/{owner}/{repo}`), and remote tag uniqueness (`GET /repos/{owner}/{repo}/tags/{tag}`) before bumping.
  - `on_pre_publish`: resume-safe token, API base URL, and repository access check for two-phase `bump --defer-publish` -> `publish`; skips remote tag collision checks so `--resume` works after the tag is already pushed.
  - `on_pre_promote`: validates token, API base URL, repository access, and remote tag uniqueness before writing promotion changes.
  - `on_post_release`: requires host-rendered release notes, creates or idempotently reuses releases (including HTTP `409`/`422` fallback and draft lookup), expands asset globs deterministically, computes SHA-256 checksums, and attaches `checksums.txt`. Supports `dry_run`.
- **`forge.v1`**
  - `upsert_release`: creates or updates a release for `tag_name` idempotently (with `dry_run` and HTTP `409`/`422` fallback).
  - `sync_notes`: updates a release body when normalized LF content differs (with `dry_run`).
  - `upload_asset`: validates path traversal and SHA-256 digest (when non-empty), supports `replace` and `skip` conflict modes, and uploads via `multipart/form-data` (`attachment` field).

Every JSON response echoes `"protocol": "1"`.

---

## Configuration

Add the plugin to `cutver.toml`:

```toml
[plugins.gitea-publish]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/gitea-publish-v0.1.0/gitea-publish.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["lifecycle.v1", "forge.v1"]
events = ["on_pre_bump", "on_pre_publish", "on_pre_promote", "on_post_release"]

[plugins.gitea-publish.permissions]
network = ["codeberg.org"] # or your Gitea / Forgejo host
env = ["CODEBERG_TOKEN"]   # or GITEA_TOKEN / FORGEJO_TOKEN
filesystem = ["cutver.toml", "dist"]

[plugins.gitea-publish.config]
# Required unless provided via env vars. Example hosts:
#   Codeberg: https://codeberg.org/api/v1
#   Self-hosted Gitea/Forgejo: https://git.example.com/api/v1
api_url = "https://codeberg.org/api/v1"

# Repository slug ("owner/repo"). Optional if supplied via env vars.
repository = "owner/repo"

# Asset files or globs (*, ?, **) to upload during on_post_release
assets = ["dist/*.tar.gz", "dist/*.zip"]

# Compute SHA-256 digests and attach checksums.txt (default: true when assets is non-empty)
checksums = true

# Create release as draft (default: false)
draft = false

# Explicit prerelease flag (default: auto-detected from SemVer)
# prerelease = false

# Release title template (default: "{tag}")
title_template = "Release {version}"

# Optional branch or commit SHA target when creating a release
# target_commitish = "main"
```

Unknown keys in `[plugins.gitea-publish.config]` are rejected so configuration typos fail closed.
If `cutver.toml` or `[plugins.gitea-publish.config]` is missing, defaults are used; malformed TOML,
unreadable/non-UTF-8 files, and wrong table shapes abort the invocation.

---

## Resolution Precedence

- **Token** (`Authorization: token <token>`):
  `GITEA_TOKEN` -> `FORGEJO_TOKEN` -> `CODEBERG_TOKEN` (missing or blank fails closed).
- **API base URL** (no default host; missing fails closed):
  `config.api_url` -> `GITEA_API_URL` -> `FORGEJO_API_URL` -> normalized `GITEA_SERVER_URL` (`<trimmed>/api/v1`) -> normalized `FORGEJO_SERVER_URL` (`<trimmed>/api/v1`).
  Server URLs append `/api/v1` only when not already present.
- **Repository (`owner/repo`)**:
  `config.repository` -> `GITEA_REPOSITORY` -> `FORGEJO_REPOSITORY` -> `GITHUB_REPOSITORY`.

## Environment Variable Overrides

| Environment Variable | Description |
| --- | --- |
| `GITEA_TOKEN`, `FORGEJO_TOKEN`, `CODEBERG_TOKEN` | Personal access token with repository write/release scope. |
| `GITEA_API_URL`, `FORGEJO_API_URL` | Full REST API v1 base URL (for example `https://codeberg.org/api/v1`). |
| `GITEA_SERVER_URL`, `FORGEJO_SERVER_URL` | Server root URL; `/api/v1` is appended when absent. |
| `GITEA_REPOSITORY`, `FORGEJO_REPOSITORY`, `GITHUB_REPOSITORY` | Repository slug (`owner/repo`). |
| `GITEA_PUBLISH_ASSETS` | Comma-separated asset paths or glob patterns. |
| `GITEA_PUBLISH_DRAFT` | `true`/`false` or `1`/`0`. |
| `GITEA_PUBLISH_CHECKSUMS` | `true`/`false` or `1`/`0`. |
| `GITEA_PUBLISH_TITLE` | Release title template (`{tag}`, `{version}`). |

---

## Building from Source

```bash
# Build WASM module
cargo build --release --target wasm32-wasip1 -p gitea-publish

# Run test suite
cargo test -p gitea-publish
```
