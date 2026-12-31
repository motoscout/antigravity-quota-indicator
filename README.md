# Antigravity Quota Indicator

A zero-dependency Python **MCP App** plugin for the Google Antigravity App that surfaces your 4 model quota buckets in the left navigation drawer (and auxiliary side pane) as `Quotas: <pips>`, opening a detailed breakdown view when selected.

Runs directly on Python 3.10+ stdlib with **Connect HTTP+JSON** — no build step, no third-party packages, and cross-platform across Linux, macOS, and Windows.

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

1. Antigravity launches `python3 ${PLUGIN_ROOT}/server.py` over stdio MCP.
2. When `ANTIGRAVITY_LS_ADDRESS` and `ANTIGRAVITY_CSRF_TOKEN` are available (via env vars or `--ls-address` / `--csrf`), a background thread sends Connect HTTP+JSON `POST` requests to `/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary`.
3. It exposes `open_quota_indicator` with both `global` (left navigation drawer) and `aux_pane` (side pane) MCP App entrypoints pointing to `ui://antigravity-quota-indicator/app.html` (read from `app.html` on disk for instant UI iteration).
4. It emits `notifications/tools/list_changed` **only after `initialize` and only when the `Quotas: <pips>` title actually changes**.

## Important Platform Note

Antigravity's MCP server spawner does **not** currently inject `ANTIGRAVITY_LS_ADDRESS` or `ANTIGRAVITY_CSRF_TOKEN` into plugin MCP server subprocesses (those are only passed to agent shell commands), and the `agy` CLI does not yet provide a non-interactive `agy usage --json` subcommand. As a result, when launched automatically inside the App without those env vars explicitly configured, this plugin displays `Quotas: ⬜⬜⬜⬜` (offline). Once Antigravity exposes a sanctioned read-only quota API for plugins, this server is ready to connect directly without re-architecting.

For UI previews or offline testing, pass `--mock` to cycle through all 4 pip states on **Refresh**.

## Install

Clone directly into your Antigravity plugins directory:

```bash
git clone https://github.com/motoscout/antigravity-quota-indicator.git \
  ~/.gemini/config/plugins/antigravity-quota-indicator
```

Or run the install script from a local checkout:

```bash
./scripts/install.sh
```

Reload MCP servers (or restart the Antigravity App) if the plugin does not appear immediately.

## CLI Flags & Environment Variables

| Flag | Env Var | Default | Description |
| --- | --- | --- | --- |
| `--ls-address` | `ANTIGRAVITY_LS_ADDRESS` | — | Local Antigravity Language Server address (`host:port`) |
| `--csrf` | `ANTIGRAVITY_CSRF_TOKEN` | — | CSRF token for `x-codeium-csrf-token` header |
| `--interval` | `QUOTA_POLL_INTERVAL_SECS` | `15` | Background polling interval in seconds |
| `--html` | `QUOTA_APP_HTML` | `./app.html` | Path to self-contained MCP App HTML document |
| `--mock` | — | `false` | Run with mock cycling quota states (for offline testing) |

## Running Tests

```bash
python3 -m unittest discover -s tests -v
```

## Layout

- `plugin.json`, `mcp_config.json`, `assets/logo.svg` — Antigravity plugin manifest, MCP config, and icon
- `server.py` — Zero-dependency Python 3 stdio MCP App server and Connect HTTP+JSON poller
- `app.html` — Self-contained SEP-1865 detail view (no external fetches)
- `scripts/install.sh` — Local copy-install helper
- `tests/test_server.py` — Unit, HTTP Connect integration, and stdio MCP lifecycle tests
