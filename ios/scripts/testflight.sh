#!/usr/bin/env bash
# Builds, archives, and uploads the Beam iOS app and Share Extension for TestFlight.
#   testflight.sh check     unsigned Release device build + bundle compliance checks
#   testflight.sh archive   signed Release archive -> ios/build/Beam.xcarchive
#   testflight.sh upload    archive + export with destination=upload to App Store Connect
set -euo pipefail

mode=${1:-check}
case $mode in
  check | archive | upload) ;;
  *) echo "usage: $0 check|archive|upload" >&2; exit 2 ;;
esac

export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

ios=$(cd "$(dirname "$0")/.." && pwd)
sdk=iphoneos
configuration=Release
build_number=${BUILD_NUMBER:-$(date -u +%y%m%d%H%M)}

verify_bundle() {
  local app=$1
  local plist=$app/Info.plist
  echo "verifying $app"
  [[ -f $app/PrivacyInfo.xcprivacy ]] || { echo "FAIL: Beam PrivacyInfo.xcprivacy missing" >&2; exit 1; }
  [[ -f $app/PlugIns/BeamShare.appex/PrivacyInfo.xcprivacy ]] || { echo "FAIL: BeamShare PrivacyInfo.xcprivacy missing" >&2; exit 1; }
  local enc
  enc=$(/usr/libexec/PlistBuddy -c "Print :ITSAppUsesNonExemptEncryption" "$plist" 2>/dev/null || echo "")
  [[ $enc == false ]] || { echo "FAIL: ITSAppUsesNonExemptEncryption must be false (got '$enc')" >&2; exit 1; }
  local actual_build
  actual_build=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$plist" 2>/dev/null || echo "")
  [[ $actual_build == "$build_number" ]] || { echo "FAIL: CFBundleVersion $actual_build != $build_number" >&2; exit 1; }
  echo "OK: bundle checks passed (build $actual_build)"
}

cd "$ios"
xcodegen generate --quiet

xcargs=()
[[ -n ${BEAM_TEAM_ID:-} ]] && xcargs+=("DEVELOPMENT_TEAM=$BEAM_TEAM_ID")
[[ -n ${BEAM_BUNDLE_ID:-} ]] && xcargs+=("BEAM_BUNDLE_ID=$BEAM_BUNDLE_ID")
auth=()
if [[ -n ${ASC_KEY_PATH:-} && -n ${ASC_KEY_ID:-} && -n ${ASC_ISSUER_ID:-} ]]; then
  auth+=(-authenticationKeyPath "$ASC_KEY_PATH" -authenticationKeyID "$ASC_KEY_ID" -authenticationKeyIssuerID "$ASC_ISSUER_ID")
fi

manual_signing=0
if [[ -n ${BEAM_APP_PROFILE:-} && -n ${BEAM_SHARE_PROFILE:-} ]]; then
  manual_signing=1
  xcargs+=(
    "BEAM_CODE_SIGN_STYLE=Manual"
    "BEAM_APP_PROFILE=$BEAM_APP_PROFILE"
    "BEAM_SHARE_PROFILE=$BEAM_SHARE_PROFILE"
  )
  [[ -n ${BEAM_SIGN_IDENTITY:-} ]] && xcargs+=("BEAM_CODE_SIGN_IDENTITY=$BEAM_SIGN_IDENTITY")
  [[ -n ${BEAM_KEYCHAIN:-} ]] && xcargs+=("OTHER_CODE_SIGN_FLAGS=--keychain $BEAM_KEYCHAIN")
fi

if [[ $mode == check ]]; then
  xcodebuild -project Beam.xcodeproj -scheme Beam -configuration "$configuration" -sdk "$sdk" \
    -derivedDataPath build/DeviceDerivedData SYMROOT="$ios/build/DeviceProducts" \
    CURRENT_PROJECT_VERSION="$build_number" CODE_SIGNING_ALLOWED=NO -quiet \
    ${xcargs[@]+"${xcargs[@]}"} build
  app="$ios/build/DeviceProducts/$configuration-$sdk/Beam.app"
  verify_bundle "$app"
  echo "$app"
  exit 0
fi

archive_path="$ios/build/Beam.xcarchive"
rm -rf "$archive_path"
if [[ $manual_signing -eq 1 ]]; then
  xcodebuild -project Beam.xcodeproj -scheme Beam -configuration "$configuration" -sdk "$sdk" \
    -derivedDataPath build/ArchiveDerivedData -archivePath "$archive_path" \
    CURRENT_PROJECT_VERSION="$build_number" \
    ${xcargs[@]+"${xcargs[@]}"} archive
else
  xcodebuild -project Beam.xcodeproj -scheme Beam -configuration "$configuration" -sdk "$sdk" \
    -derivedDataPath build/ArchiveDerivedData -archivePath "$archive_path" \
    CURRENT_PROJECT_VERSION="$build_number" -allowProvisioningUpdates \
    ${auth[@]+"${auth[@]}"} ${xcargs[@]+"${xcargs[@]}"} archive
fi
app="$archive_path/Products/Applications/Beam.app"
verify_bundle "$app"
echo "archived $archive_path (build $build_number)"

if [[ $mode == upload ]]; then
  export_plist="$ios/build/ExportOptions.plist"
  team_entry=""
  if [[ -n ${BEAM_TEAM_ID:-} ]]; then
    team_entry="	<key>teamID</key><string>$BEAM_TEAM_ID</string>"
  fi
  if [[ $manual_signing -eq 1 ]]; then
    bundle_id=${BEAM_BUNDLE_ID:-com.perkelelabs.beam}
    cert_entry=""
    if [[ -n ${BEAM_SIGN_IDENTITY:-} ]]; then
      cert_entry="	<key>signingCertificate</key><string>$BEAM_SIGN_IDENTITY</string>"
    fi
    cat >"$export_plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>method</key><string>app-store-connect</string>
	<key>destination</key><string>upload</string>
	<key>signingStyle</key><string>manual</string>
	<key>manageAppVersionAndBuildNumber</key><false/>
$team_entry
$cert_entry
	<key>provisioningProfiles</key>
	<dict>
		<key>${bundle_id}</key><string>${BEAM_APP_PROFILE}</string>
		<key>${bundle_id}.share</key><string>${BEAM_SHARE_PROFILE}</string>
	</dict>
</dict>
</plist>
EOF
    xcodebuild -exportArchive -archivePath "$archive_path" -exportOptionsPlist "$export_plist" \
      ${auth[@]+"${auth[@]}"}
  else
    cat >"$export_plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>method</key><string>app-store-connect</string>
	<key>destination</key><string>upload</string>
	<key>signingStyle</key><string>automatic</string>
	<key>manageAppVersionAndBuildNumber</key><false/>
$team_entry
</dict>
</plist>
EOF
    xcodebuild -exportArchive -archivePath "$archive_path" -exportOptionsPlist "$export_plist" \
      -allowProvisioningUpdates ${auth[@]+"${auth[@]}"}
  fi
  echo "uploaded build $build_number to App Store Connect"
fi
