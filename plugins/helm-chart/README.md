# helm-chart (Cutver Plugin)

Official Cutver plugin implementing `manifest.v1` (`read` and `write`) for Helm `Chart.yaml`.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk`.

## Behavior

- Reads the top-level (column-0) `version:` field, ignoring comments and nested entries such as `dependencies:`.
- Surgically updates `version:` preserving quote style (`"`, `'`, or bare), spacing, inline comments, and line endings (`\r\n` or `\n`).
- Synchronizes top-level `appVersion:` according to `HELM_CHART_SYNC_APP_VERSION`:
  - `match` (default): updates `appVersion` only when it equals `current_version` or `v{current_version}`, preserving the `v` prefix and quote style.
  - `always`: always updates `appVersion` when present.
  - `never`: leaves `appVersion` untouched.

## Configuration

```toml
[[manifest]]
path = "charts/app/Chart.yaml"
kind = "helm-chart"

[plugins.helm-chart]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/helm-chart-v0.1.0/helm-chart.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["manifest.v1"]
manifest_match = ["**/Chart.yaml"]

[plugins.helm-chart.permissions]
env = ["HELM_CHART_SYNC_APP_VERSION"]
```

## Building from Source

```bash
cargo build --release --target wasm32-wasip1 -p helm-chart
cargo test -p helm-chart
```
