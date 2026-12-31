# Antigravity Quota Indicator

A live **MCP App** plugin for the Google Antigravity App that surfaces your 4 model quota buckets directly in the left navigation drawer (and auxiliary side pane) as `Quotas: <pips>`, opening a detailed breakdown view when selected.

Compiled hermetically as a single Rust binary with **Bazel** — no Node.js or runtime Python required.

## Tab Format & Pip Legend

The entrypoint label always shows your 4 buckets in fixed left-to-right order:

```text
Quotas: [Gemini 5h][Gemini Weekly][3P 5h][3P Weekly]
```

For example: `Quotas: 🟩🟨🟩🟥`

| Pip | Meaning |
| --- | --- |
| `🟩` | Healthy (> 50% remaining) |
| `🟨` | Warning (> 20% to 50% remaining) |
| `🟥` | Low (≤ 20% remaining) |
| `⬛` | Exhausted (0% remaining) |
| `🟦` | Inactive (5-hour limit disabled because its weekly quota is exhausted or unavailable) |
| `⬜` | Unavailable / disconnected from the local Antigravity Language Server |

## How It Works

1. The plugin launches `bin/run.sh` (which executes `bin/quota_mcp_server`) over stdio MCP.
2. On startup, the server connects to the local Antigravity Language Server gRPC endpoint using the environment variables injected into plugin MCP servers (`ANTIGRAVITY_LS_ADDRESS` and `ANTIGRAVITY_CSRF_TOKEN`) and calls `/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary`.
3. It exposes `open_quota_indicator` with both `global` (left navigation drawer) and `aux_pane` (side pane) MCP App entrypoints pointing to an embedded, self-contained HTML view (`ui://antigravity-quota-indicator/app.html`).
4. A background poller checks quota every 15 seconds (configurable via `QUOTA_POLL_INTERVAL_SECS` or `--interval`) and emits `notifications/tools/list_changed` **only when the `Quotas: <pips>` title actually changes**.

## Quick Install (GitHub Release)

Download the prebuilt Linux x64 bundle from the [latest release](https://github.com/motoscout/antigravity-quota-indicator/releases/latest):

```bash
mkdir -p ~/.gemini/config/plugins/antigravity-quota-indicator
curl -fsSL https://github.com/motoscout/antigravity-quota-indicator/releases/download/v0.1.0/antigravity-quota-indicator-0.1.0-linux-x64.tar.gz \
  | tar -xz -C ~/.gemini/config/plugins/antigravity-quota-indicator
chmod +x ~/.gemini/config/plugins/antigravity-quota-indicator/bin/run.sh ~/.gemini/config/plugins/antigravity-quota-indicator/bin/quota_mcp_server
```

Restart or refresh the Antigravity App if the new plugin does not appear immediately.

## Build From Source (Bazel)

Requires [Bazelisk](https://github.com/bazelbuild/bazelisk) / Bazel `9.1.1` (pinned in `.bazelversion`).

```bash
# Run unit tests
bazel test //server:quota_mcp_server_test --test_output=errors

# Build optimized release binary and plugin bundle
bazel build -c opt //server:quota_mcp_server //packaging:plugin_bundle

# Build and install directly to ~/.gemini/config/plugins/antigravity-quota-indicator
./scripts/install.sh
```

The packaged tarball is written to `bazel-bin/packaging/antigravity-quota-indicator-0.1.0-linux-x64.tar.gz`.

## CLI Flags & Environment Variables

| Flag | Env Var | Default | Description |
| --- | --- | --- | --- |
| `--ls-address` | `ANTIGRAVITY_LS_ADDRESS` | — | Local Antigravity Language Server address (`host:port`) |
| `--csrf` | `ANTIGRAVITY_CSRF_TOKEN` | — | CSRF token for `x-codeium-csrf-token` metadata |
| `--interval` | `QUOTA_POLL_INTERVAL_SECS` | `15` | Background polling interval in seconds |
| `--mock` | — | `false` | Run with mock cycling quota states (for offline testing) |

## Repository Layout

- `plugin.json`, `mcp_config.json`, `assets/logo.svg` — Antigravity plugin manifest, MCP config, and icon
- `proto/quota_summary.proto` — Verified `RetrieveUserQuotaSummary` wire schema (including the `QuotaSummaryGroups` wrapper)
- `server/` — Rust MCP App server, tonic gRPC client, zero-dep JSON parser/serializer, quota logic, and embedded `src/app.html`
- `packaging/` — Deterministic Bazel `.tar.gz` packager
- `scripts/install.sh` — Local build-and-install helper
