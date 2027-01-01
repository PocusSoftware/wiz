#!/bin/sh
# Builds Wiz.app for iOS and installs it: scripts/ios.sh sim (the booted simulator) or
# scripts/ios.sh device (a connected iPhone or iPad).
# A device needs a provisioning profile for the bundle id, which Xcode makes once: in a new
# iOS App project with the same bundle id and your team, pick the device and press Run.
# WIZ_IOS_BUNDLE_ID sets the bundle id when software.pocus.wiz belongs to another team.
set -e
cd "$(dirname "$0")/.."
case "$1" in
    sim) TARGET=aarch64-apple-ios-sim ;;
    device) TARGET=aarch64-apple-ios ;;
    *) echo "usage: $0 sim|device" >&2; exit 1 ;;
esac
# rustup's toolchain has the iOS targets, a Homebrew cargo earlier on PATH does not.
export PATH="$HOME/.cargo/bin:$PATH"
rustup target add "$TARGET" >/dev/null
BUNDLE_ID=${WIZ_IOS_BUNDLE_ID:-software.pocus.wiz}
MIN_OS=15.0
IPHONEOS_DEPLOYMENT_TARGET=$MIN_OS cargo build --release -p wiz --target "$TARGET"
APP=dist/ios/Wiz.app
rm -rf "$APP"
mkdir -p "$APP"
cp "target/$TARGET/release/wiz" "$APP/wiz"
sips -z 120 120 crates/app/assets/brand/icon-512.png --out "$APP/AppIcon60x60@2x.png" >/dev/null
sips -z 180 180 crates/app/assets/brand/icon-512.png --out "$APP/AppIcon60x60@3x.png" >/dev/null
cp crates/app/assets/fonts/*-OFL.txt COPYING COPYING.LESSER "$APP/"
VERSION=$(scripts/version.sh)
BUILD=$(git rev-list --count HEAD 2>/dev/null || echo 1)
cat > "$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Wiz</string>
  <key>CFBundleDisplayName</key><string>Wiz</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>wiz</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleIcons</key>
  <dict>
    <key>CFBundlePrimaryIcon</key>
    <dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array></dict>
  </dict>
  <key>MinimumOSVersion</key><string>$MIN_OS</string>
  <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>UILaunchScreen</key><dict/>
  <key>UIRequiresFullScreen</key><true/>
  <key>UIApplicationSceneManifest</key>
  <dict>
    <key>UIApplicationSupportsMultipleScenes</key><false/>
    <key>UISceneConfigurations</key>
    <dict>
      <key>UIWindowSceneSessionRoleApplication</key>
      <array>
        <dict>
          <key>UISceneConfigurationName</key><string>Default Configuration</string>
          <key>UISceneDelegateClassName</key><string>GPUIIosSceneDelegate</string>
        </dict>
      </array>
    </dict>
  </dict>
  <key>UISupportedInterfaceOrientations</key>
  <array>
    <string>UIInterfaceOrientationPortrait</string>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Wiz connects to servers on your local network over SSH.</string>
</dict>
</plist>
PLIST

if [ "$1" = sim ]; then
  codesign --force --sign - "$APP"
  xcrun simctl install booted "$APP"
  xcrun simctl launch booted "$BUNDLE_ID"
  exit 0
fi

PROFILE=""
for p in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/*.mobileprovision \
         "$HOME/Library/MobileDevice/Provisioning Profiles"/*.mobileprovision; do
  [ -f "$p" ] || continue
  id=$(security cms -D -i "$p" 2>/dev/null | plutil -extract Entitlements.application-identifier raw -o - - 2>/dev/null)
  case "$id" in
    *".$BUNDLE_ID"|*".*") PROFILE=$p; break ;;
  esac
done
if [ -z "$PROFILE" ]; then
  echo "No provisioning profile for $BUNDLE_ID. Make one in Xcode (see the top of $0)." >&2
  exit 1
fi
cp "$PROFILE" "$APP/embedded.mobileprovision"
ENTITLEMENTS=$(mktemp)
trap 'rm -f "$ENTITLEMENTS"' EXIT
security cms -D -i "$PROFILE" | plutil -extract Entitlements xml1 -o "$ENTITLEMENTS" -
TEAM=$(plutil -extract com.apple.developer.team-identifier raw -o - "$ENTITLEMENTS")
plutil -replace application-identifier -string "$TEAM.$BUNDLE_ID" "$ENTITLEMENTS"
IDENTITY=$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')
codesign --force --sign "$IDENTITY" --entitlements "$ENTITLEMENTS" "$APP"
DEVICES=$(mktemp)
xcrun devicectl list devices --quiet --json-output "$DEVICES" >/dev/null 2>&1 || true
DEVICE=$(python3 -I - "$DEVICES" <<'PY'
import json, sys
try:
    devices = json.load(open(sys.argv[1]))["result"]["devices"]
except (OSError, ValueError, KeyError):
    devices = []
for d in devices:
    hw = d.get("hardwareProperties", {})
    if hw.get("platform") == "iOS" and d.get("connectionProperties", {}).get("tunnelState") != "unavailable":
        print(d["identifier"])
        break
PY
)
rm -f "$DEVICES"
if [ -z "$DEVICE" ]; then
  echo "Built $APP. No device connected: plug it in and run this again." >&2
  exit 1
fi
xcrun devicectl device install app --device "$DEVICE" "$APP"
xcrun devicectl device process launch --device "$DEVICE" "$BUNDLE_ID"
