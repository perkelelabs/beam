# Beam for iPhone

Native SwiftUI iOS client and Share Sheet extension (`BeamShare`) for beaming photos, videos, files, links, and text to a Linux host running `beam` over Tailscale. Zero third-party dependencies.

## Features

- **Native Share Sheet target (`BeamShare`):** Beam directly from Photos, Safari, Files, Screenshots, or any app that opens the iOS Share Sheet without Apple Shortcuts.
- **Low-memory streaming:** Single files upload directly from disk via `URLSession.uploadTask(fromFile:)`. Multi-file batches stream into a temporary disk-backed `multipart/form-data` file in 64 KB chunks so large videos stay inside iOS Share Extension memory limits.
- **1-tap auto-send:** When enabled (default), tapping **Beam** in the Share Sheet immediately beams to your default host with a live progress bar and closes automatically.
- **Wi-Fi Aware (iOS 26+):** Supports `com.apple.developer.wifi-aware` (`Subscribe`) and `DeviceDiscoveryUI` pairing (`_beam._tcp`). When paired to a Linux host running `beam nan publish`, Beam automatically tries direct offline Wi-Fi Aware first and falls back to Tailscale HTTPS seamlessly.
- **Main app (`Beam`):** QR code pairing, Quick Send (PhotosPicker, Files picker, clipboard beaming, text/link sender), recent drops list, and Outbox downloads from Linux.

## Build and test (simulator)

Requires Xcode and XcodeGen (`brew install xcodegen`). `Beam.xcodeproj` is generated from `project.yml` and not checked in.

```sh
./scripts/ios-test.sh
```

## Install on your iPhone

1. Install XcodeGen on your Mac: `brew install xcodegen`.
2. Create `ios/Config/Local.xcconfig` (gitignored) with your Apple Developer team ID:
   ```xcconfig
   DEVELOPMENT_TEAM = ABCDE12345
   ```
   Optional overrides if running multiple builds side by side:
   ```xcconfig
   BEAM_BUNDLE_ID = com.example.beam
   BEAM_DISPLAY_NAME = Beam
   ```
3. Generate the project:
   ```sh
   cd ios && xcodegen generate && open Beam.xcodeproj
   ```
4. Select your iPhone as the run destination and press **Run**.
   - **Signing note:** `Beam` and `BeamShare` share paired host settings through an App Group (`group.$(BEAM_BUNDLE_ID)`). Provisioning an App Group on a physical iPhone requires a paid Apple Developer account. On a free Personal Team, Xcode will refuse the App Group entitlement until you remove it or use a paid team.
5. On the iPhone:
   - Make sure Tailscale or WireGuard is enabled.
   - Open **Beam**, tap **Scan QR Code**, and scan the QR code printed by `beam setup` on Linux (or `beam setup --pair-qr` to embed the token directly; enabled automatically when `public_url` is set for WireGuard HTTP).
   - Direct HTTP is allowed for local/WireGuard IP literals (via `NSAllowsLocalNetworking`) and `*.wg` domains (via `NSExceptionDomains`).
   - In Photos, Safari, or Files, tap **Share** and choose **Beam** (tap **More** -> **Edit** the first time to pin it to your Favorites).

## TestFlight

Use `ios/scripts/testflight.sh` on macOS with Xcode and XcodeGen installed:

```sh
./ios/scripts/testflight.sh check     # unsigned Release device build and bundle checks
./ios/scripts/testflight.sh archive   # signed Release archive -> ios/build/Beam.xcarchive
./ios/scripts/testflight.sh upload    # archive and upload to App Store Connect / TestFlight
```

Set `BEAM_TEAM_ID`, `BEAM_BUNDLE_ID`, and `BUILD_NUMBER` as needed. For non-interactive signing and upload, set `ASC_KEY_PATH`, `ASC_KEY_ID`, and `ASC_ISSUER_ID` to an App Store Connect API team key.
