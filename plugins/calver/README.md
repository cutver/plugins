# calver (Cutver Plugin)

Official Cutver plugin implementing `versioning.v1` (`compute`) for SemVer 2.0 compatible calendar versioning.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk`.

## Behavior

- Emits `YYYY.M.MICRO` (default) or `YY.M.MICRO` without leading zeros so every version stays valid SemVer 2.0.
- Increments `MICRO` when the target `(year, month)` matches `current_version`; resets `MICRO` to `0` when moving forward to a new month or year.
- Fails closed on clock skew (never downgrades below `current_version`).

## Configuration

```toml
[plugins.calver]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/calver-v0.1.0/calver.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["versioning.v1"]

[plugins.calver.permissions]
env = ["CALVER_FORMAT", "CALVER_DATE"]
```

| Environment Variable | Values | Default |
| --- | --- | --- |
| `CALVER_FORMAT` | `YYYY.M.MICRO`, `YY.M.MICRO` | `YYYY.M.MICRO` |
| `CALVER_DATE` | `YYYY-MM-DD` (deterministic override) | Current UTC date |

## Building from Source

```bash
cargo build --release --target wasm32-wasip1 -p calver
cargo test -p calver
```
