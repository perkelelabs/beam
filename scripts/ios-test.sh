#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IOS_DIR="$ROOT_DIR/ios"
SIM_NAME="${BEAM_IOS_SIMULATOR:-iPhone 17}"

(cd "$IOS_DIR" && xcodegen generate --quiet)

UDID="$(xcrun simctl list devices available --json | python3 -I -c '
import json, sys
preferred = sys.argv[1]
devices = json.load(sys.stdin)["devices"]
exact = []
fallback = []
for runtime, items in devices.items():
    if ".iOS-" not in runtime:
        continue
    ver = tuple(int(p) for p in runtime.rsplit(".iOS-", 1)[1].split("-"))
    for d in items:
        if d.get("isAvailable") is False:
            continue
        name = d["name"]
        if name == preferred:
            exact.append((ver, name, d["udid"]))
        elif name.startswith("iPhone"):
            fallback.append((ver, name, d["udid"]))
pool = exact or fallback
if not pool:
    sys.exit("No available iPhone simulator found")
print(max(pool)[2])
' "$SIM_NAME")"

echo "Running Beam iOS tests on simulator $UDID..."
xcodebuild \
    -project "$IOS_DIR/Beam.xcodeproj" \
    -scheme Beam \
    -destination "id=$UDID" \
    -derivedDataPath "$IOS_DIR/build" \
    CODE_SIGNING_ALLOWED=NO \
    test
