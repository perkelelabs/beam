# Beam

Fast, zero-dependency Rust photo, video, file, and text receiver for Linux (GNOME / Wayland) over Tailscale, paired with a native SwiftUI iOS app and Share Extension.

Formerly named `ilmadrop`.

## What it does

- **Tailnet-only HTTPS:** Runs locally on `127.0.0.1:8771` and pairs with `tailscale serve --bg --https=8771 http://127.0.0.1:8771` for trusted TLS certificates without firewall holes or public internet exposure.
- **Strict auth:** Verifies `Tailscale-User-Login` against your own Tailscale account (blocking other tailnet users) plus a 192-bit secret token stored in `~/.config/beam/token` (`0600`) for all uploads and mutations.
- **Native iOS app + Share Extension (`ios/`):**
  - First-class iOS Share Sheet target (`BeamShare`) for Photos, Safari, Files, Screenshots, URLs, and text without Shortcuts.
  - Streams single files directly from disk and multi-file batches through a disk-backed multipart writer so large uploads stay well within iOS Share Extension memory limits.
  - Quick Send from the main app (PhotosPicker, Files picker, clipboard beaming) and Outbox downloads from Linux.
- **Fallback Web App & Shortcuts:**
  - Open `https://<your-host>.ts.net:8771/` on iPhone Safari for multi-photo uploads with live progress bars, clipboard beaming, and Outbox downloads.
  - Apple Shortcuts remain supported via `POST /beam/<token>` (and legacy `POST /drop/<token>`).
- **Instant desktop integration:**
  - Auto-converts `.heic`/`.heif` photos to `.jpg` via `ffmpeg` (with automatic fallback to keeping original `.heic`).
  - Copies single received photos (as PNG) or URLs/text straight to the Wayland clipboard (`wl-copy`).
  - Parks received files onto `ledge` if installed (`ledge add`).
  - Shows clickable GNOME desktop notifications (`Open`, `Show in Folder`, `Open Link`).
- **Two-way sharing:** Queue files from Linux to iPhone with `beam send <file...>`.

## Build & Test (Podman)

```bash
./scripts/podman-build.sh fmt
./scripts/podman-build.sh check
./scripts/podman-build.sh test
./scripts/podman-build.sh build
```

## Install (Linux)

```bash
./install.sh
beam setup
```

`install.sh` automatically migrates legacy `~/.config/ilmadrop` (preserving the existing token) and removes the old `ilmadrop.service` and `~/.local/bin/ilmadrop` if present.

## Native iOS App

See [ios/README.md](ios/README.md) for building with XcodeGen and Xcode, configuring signing and App Groups, and enabling the Share Sheet target on your iPhone.

## Pairing QR codes

- `beam setup`: prints a QR code encoding `https://<host>.ts.net:<port>/` for Tailscale auto-pairing in the Beam iOS app or opening the mobile Web App.
- `beam setup --pair-qr`: prints a `beam://pair?...` QR code with the secret token embedded for instant one-scan pairing even without Tailscale user headers.
- `beam setup --svg /path/to/qr.svg`: writes the QR code as an SVG file.

## Configuration

Optional `~/.config/beam/config.toml`:

```toml
bind = "127.0.0.1"
port = 8771
save_dir = "~/Downloads"
convert_heic = true
copy_image_to_clipboard = true
copy_text_to_clipboard = true
push_to_ledge = true
notify = true
max_upload_mb = 2048
```
