# gitlab-publish (Cutver Plugin)

Official Cutver plugin that publishes releases and Generic Package Registry assets to GitLab.com and self-hosted GitLab instances.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk` `0.3.0`.

## Capabilities

- **`lifecycle.v1`**
  - `on_pre_bump`: verifies token presence, project reachability (`GET /projects/:id`), and remote tag uniqueness (`GET /projects/:id/repository/tags/:tag_name`).
  - `on_pre_publish`: resume-safe token and project access check for two-phase `bump --defer-publish` -> `publish`; skips remote tag collision checks so `--resume` works after the tag is already pushed.
  - `on_pre_promote`: validates token, project access, and remote tag uniqueness before writing promotion changes.
  - `on_post_release`: creates the release from `PostReleasePayload.notes` (failing closed if missing), resumes existing releases on HTTP `409`, resolves asset globs deterministically, uploads missing files to the Generic Package Registry, attaches release asset links (`link_type: "package"`), and attaches `checksums.txt` when enabled.
- **`forge.v1`**
  - `upsert_release`: idempotently creates or updates a GitLab release (comparing `name` and LF-normalized `description` when `notes` is supplied; GitLab releases have no `draft` or `prerelease` API flag).
  - `sync_notes`: updates `description` on an existing release only when LF-normalized notes differ.
  - `upload_asset`: validates path safety and optional lowercase SHA-256 digest, handles `replace` and `skip` conflict modes, and uploads via the Generic Package Registry plus release asset links.

---

## Authentication

The plugin selects the first non-empty token in this order:

| Variable | Header | Notes |
| --- | --- | --- |
| `GITLAB_TOKEN` | `PRIVATE-TOKEN: <token>` | Personal, project, or group access token with `api` scope. |
| `CI_JOB_TOKEN` | `JOB-TOKEN: <token>` | Fallback for GitLab CI pipelines. |

If neither variable is set to a non-empty value, execution fails closed.

---

## Configuration

Add the plugin to `cutver.toml`:

```toml
[plugins.gitlab-publish]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/gitlab-publish-v0.1.0/gitlab-publish.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["lifecycle.v1", "forge.v1"]
events = ["on_pre_bump", "on_pre_publish", "on_pre_promote", "on_post_release"]

[plugins.gitlab-publish.permissions]
network = ["gitlab.com"]
env = ["GITLAB_TOKEN"]
filesystem = ["cutver.toml", "dist"]

[plugins.gitlab-publish.config]
# Numeric project ID ("12345") or namespace path ("group/subgroup/repo").
project = "group/subgroup/repo"

# Optional override for self-hosted GitLab instances (defaults to https://gitlab.com/api/v4).
# api_url = "https://gitlab.example.com/api/v4"

# File paths or glob patterns (*, ?, **) to upload as release assets.
assets = ["dist/*.tar.gz", "dist/*.zip"]

# Compute SHA-256 and attach checksums.txt (default: true when assets are non-empty).
checksums = true

# Release title template (supports {tag} and {version}; default: "{tag}").
title_template = "Release {version}"

# Generic Package Registry package name ([a-zA-Z0-9._-]+; default: "releases").
package_name = "releases"

# Optional milestone titles associated with newly created releases.
# milestones = ["1.0.0"]

# Optional Git ref (branch, tag, or commit SHA) used if the tag does not yet exist.
# ref_name = "main"
```

### Self-hosted GitLab

Set `api_url` in `[plugins.gitlab-publish.config]`, or provide `GITLAB_API_URL` or `CI_API_V4_URL`, and list the instance hostname under `permissions.network`. Trailing slashes are trimmed; only `http://` and `https://` base URLs are accepted.

### Environment Fallbacks and Overrides

| Variable | Precedence / Behavior |
| --- | --- |
| `GITLAB_PROJECT` | Used when `config.project` is unset (checked before `CI_PROJECT_ID` and `CI_PROJECT_PATH`). |
| `CI_PROJECT_ID` | Fallback project identifier. |
| `CI_PROJECT_PATH` | Fallback project namespace path (`group/subgroup/repo`). |
| `GITLAB_API_URL` | Used when `config.api_url` is unset (checked before `CI_API_V4_URL`). |
| `CI_API_V4_URL` | Fallback API v4 base URL. |
| `GITLAB_PUBLISH_ASSETS` | Comma-separated asset paths or glob patterns overriding `config.assets`. |
| `GITLAB_PUBLISH_CHECKSUMS` | Boolean (`true`/`false`/`1`/`0`) overriding `config.checksums`. |
| `GITLAB_PUBLISH_TITLE` | Non-empty title template overriding `config.title_template`. |
| `GITLAB_PUBLISH_PACKAGE_NAME` | Validated package name overriding `config.package_name`. |

---

## Building from Source

```bash
# Build WASM module
cargo build --release --target wasm32-wasip1 -p gitlab-publish

# Run test suite
cargo test -p gitlab-publish
```
