#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="${HOME}/.gemini/config/plugins/antigravity-quota-indicator"
BUNDLE="${REPO_ROOT}/bazel-bin/packaging/antigravity-quota-indicator-0.1.0-linux-x64.tar.gz"

echo "Building plugin bundle with Bazel..."
(cd "${REPO_ROOT}" && bazel build -c opt //packaging:plugin_bundle)

echo "Installing to ${PLUGIN_DIR}..."
rm -rf "${PLUGIN_DIR}"
mkdir -p "${PLUGIN_DIR}"
tar -xzf "${BUNDLE}" -C "${PLUGIN_DIR}"
chmod +x "${PLUGIN_DIR}/bin/run.sh" "${PLUGIN_DIR}/bin/quota_mcp_server"

echo "Installed antigravity-quota-indicator successfully."
echo "If the plugin does not appear immediately in Antigravity, refresh or restart the app."
