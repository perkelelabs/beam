#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PORT="${BEAM_PORT:-8771}"

echo "==> Running checks and tests inside Podman..."
"$ROOT_DIR/scripts/podman-build.sh" check
"$ROOT_DIR/scripts/podman-build.sh" test

# Migrate legacy ilmadrop config (preserving existing token) if present.
if [[ -d "$HOME/.config/ilmadrop" && ! -e "$HOME/.config/beam" ]]; then
    echo "==> Migrating ~/.config/ilmadrop to ~/.config/beam..."
    mv "$HOME/.config/ilmadrop" "$HOME/.config/beam"
fi

echo "==> Building and installing ~/.local/bin/beam..."
"$ROOT_DIR/scripts/podman-build.sh" install

# Remove legacy ilmadrop systemd service and binary if present.
mkdir -p "$HOME/.config/systemd/user"
if [[ -f "$HOME/.config/systemd/user/ilmadrop.service" ]]; then
    echo "==> Removing legacy ilmadrop.service..."
    systemctl --user disable --now ilmadrop.service 2>/dev/null || true
    rm -f "$HOME/.config/systemd/user/ilmadrop.service"
fi
if [[ -e "$HOME/.local/bin/ilmadrop" ]]; then
    echo "==> Removing legacy ~/.local/bin/ilmadrop..."
    rm -f "$HOME/.local/bin/ilmadrop"
fi

echo "==> Installing systemd user service..."
cp "$ROOT_DIR/systemd/beam.service" "$HOME/.config/systemd/user/beam.service"
systemctl --user daemon-reload
systemctl --user enable --now beam.service
systemctl --user restart beam.service

CONFIG_TOML="${XDG_CONFIG_HOME:-$HOME/.config}/beam/config.toml"
USES_CUSTOM_ENDPOINT=0
if [[ -f "$CONFIG_TOML" ]]; then
    if grep -Eq '^[[:space:]]*public_url[[:space:]]*=[[:space:]]*"[^"]+"' "$CONFIG_TOML"; then
        USES_CUSTOM_ENDPOINT=1
    elif grep -Eq '^[[:space:]]*bind[[:space:]]*=[[:space:]]*"[^"]+"' "$CONFIG_TOML" && \
         ! grep -Eq '^[[:space:]]*bind[[:space:]]*=[[:space:]]*"(127\.0\.0\.1|localhost|::1)"' "$CONFIG_TOML"; then
        USES_CUSTOM_ENDPOINT=1
    fi
fi

if [[ "$USES_CUSTOM_ENDPOINT" -eq 0 ]] && command -v tailscale >/dev/null 2>&1; then
    echo "==> Exposing tailnet-only HTTPS endpoint via Tailscale Serve (:${PORT})..."
    tailscale serve --bg --https="${PORT}" "http://127.0.0.1:${PORT}"
else
    echo "==> Skipping Tailscale Serve (custom public_url or non-loopback bind configured)."
fi

echo ""
"$HOME/.local/bin/beam" status
