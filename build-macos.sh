#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
[[ "$(uname -s)-$(uname -m)" == Darwin-arm64 ]]
export CARGO_TARGET_DIR="$PWD/target"
export MACOSX_DEPLOYMENT_TARGET=14.0
export LIBCLANG_PATH="$(dirname "$(xcrun -f clang)")/../lib"
rev=f79e7f43e3bdc27815588d760df126802adbd799
helper="$CARGO_TARGET_DIR/anisette-source"
if [[ ! -d "$helper" ]]; then
  git clone https://github.com/fdkevin0/anisette-server-rs.git "$helper"
  git -C "$helper" checkout --detach "$rev"
fi
[[ "$(git -C "$helper" rev-parse HEAD)" == "$rev" && -z "$(git -C "$helper" status --porcelain)" ]]
cargo build --locked --release --manifest-path "$helper/Cargo.toml" --bin anisette-server
bin="$CARGO_TARGET_DIR/release"
codesign --force --sign - "$bin/anisette-server"
export FERRY_HELPER_SHA256
FERRY_HELPER_SHA256=$(shasum -a 256 "$bin/anisette-server" | cut -d' ' -f1)
cargo test --locked --release
cargo build --locked --release
version=$(sed -n 's/^version="\(.*\)"/\1/p' Cargo.toml)
app=dist/Ferry.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/ferry" "$app/Contents/MacOS/Ferry"
cp "$bin/anisette-server" "$app/Contents/MacOS/"
cp icons/Ferry.icns "$app/Contents/Resources/"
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
[[ "$(shasum -a 256 "$app/Contents/MacOS/anisette-server" | cut -d' ' -f1)" == "$FERRY_HELPER_SHA256" ]]
ditto -c -k --keepParent "$app" "dist/Ferry-$version-macOS-arm64.zip"
