#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
[[ "$(uname -s)-$(uname -m)" == Darwin-arm64 ]]
export CARGO_TARGET_DIR="$PWD/target"
export MACOSX_DEPLOYMENT_TARGET=14.0
export LIBCLANG_PATH="$(dirname "$(xcrun -f clang)")/../lib"
bin="$CARGO_TARGET_DIR/release"
cargo test --locked --release
cargo build --locked --release
version=$(sed -n 's/^version="\(.*\)"/\1/p' Cargo.toml)
mkdir -p dist
stage=$(mktemp -d "$CARGO_TARGET_DIR/ferry-app.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Ferry.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/ferry" "$app/Contents/MacOS/Ferry"
cp icons/Ferry.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/Ferry-LICENSE"
cp licenses/fallback/isideload.txt "$app/Contents/Resources/isideload-LICENSE.txt"
cp vendor/idevice-0.1.69/LICENSE.txt "$app/Contents/Resources/idevice-LICENSE.txt"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Ferry</string>
<key>CFBundleExecutable</key><string>Ferry</string>
<key>CFBundleIdentifier</key><string>local.myloader.desktop</string>
<key>CFBundleIconFile</key><string>Ferry.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSLocalNetworkUsageDescription</key><string>Connect to paired iPhones for installation and renewal.</string>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent "$app" "$stage/Ferry.zip"
mv "$stage/Ferry.zip" "dist/Ferry-$version-macOS-arm64.zip"
