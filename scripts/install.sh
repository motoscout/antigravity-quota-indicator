#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="${HOME}/.gemini/config/plugins/antigravity-quota-indicator"

echo "Installing antigravity-quota-indicator to ${PLUGIN_DIR}..."
rm -rf "${PLUGIN_DIR}"
mkdir -p "${PLUGIN_DIR}/assets"

cp "${REPO_ROOT}/plugin.json" "${PLUGIN_DIR}/plugin.json"
cp "${REPO_ROOT}/mcp_config.json" "${PLUGIN_DIR}/mcp_config.json"
cp "${REPO_ROOT}/server.py" "${PLUGIN_DIR}/server.py"
cp "${REPO_ROOT}/app.html" "${PLUGIN_DIR}/app.html"
cp "${REPO_ROOT}/README.md" "${PLUGIN_DIR}/README.md"
cp "${REPO_ROOT}/assets/logo.svg" "${PLUGIN_DIR}/assets/logo.svg"
chmod +x "${PLUGIN_DIR}/server.py"

echo "Installed antigravity-quota-indicator successfully."
echo "Reload MCP servers or restart Antigravity if the plugin does not appear immediately."
