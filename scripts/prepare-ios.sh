#!/usr/bin/env bash
# Generates the Flutter iOS host project (macOS only) and applies TeleVault's
# settings. Run from the repo root after building libtv_ffi.a.
set -euo pipefail
cd "$(dirname "$0")/../apps/mobile"
LIB=plugins/televault_native/ios/Frameworks/libtv_ffi.a
[[ -f "$LIB" ]] || { echo "missing $LIB — run scripts/build-ios-rust.sh first"; exit 1; }

flutter config --no-enable-swift-package-manager >/dev/null
flutter create --platforms=ios --org lk.swiftlabs --project-name televault --no-pub . >/dev/null
rm -f test/widget_test.dart  # template test references a counter app this project does not have
cp ios-overlay/Podfile ios/Podfile
sed -i '' 's/IPHONEOS_DEPLOYMENT_TARGET = [0-9.]*;/IPHONEOS_DEPLOYMENT_TARGET = 14.0;/g' ios/Runner.xcodeproj/project.pbxproj

PL=ios/Runner/Info.plist
pb() { /usr/libexec/PlistBuddy -c "$1" "$PL" 2>/dev/null || true; }
set_kv() { pb "Delete :$1"; /usr/libexec/PlistBuddy -c "Add :$1 $2 $3" "$PL"; }
set_kv CFBundleDisplayName string "TeleVault"
set_kv NSPhotoLibraryUsageDescription string "TeleVault reads your original photos and videos to back them up, encrypted, to the destination you choose."
set_kv NSPhotoLibraryAddUsageDescription string "TeleVault saves restored photos and videos back to your library."
set_kv UIFileSharingEnabled bool true
set_kv LSSupportsOpeningDocumentsInPlace bool true
set_kv ITSAppUsesNonExemptEncryption bool false

ICON=ios/Runner/Assets.xcassets/AppIcon.appiconset
rm -rf "$ICON" && mkdir -p "$ICON"
cp ios-overlay/AppIcon-1024.png "$ICON/AppIcon-1024.png"
cat > "$ICON/Contents.json" <<'JSON'
{ "images": [ { "filename": "AppIcon-1024.png", "idiom": "universal", "platform": "ios", "size": "1024x1024" } ],
  "info": { "author": "xcode", "version": 1 } }
JSON
echo "iOS project prepared."
