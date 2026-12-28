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
patch="$PWD/anisette-v3.patch"
git -C "$helper" apply --index "$patch"
trap 'git -C "$helper" apply --index --reverse "$patch"' EXIT
deps=$(cargo tree --locked --manifest-path "$helper/Cargo.toml" -p anisette-server --edges normal --prefix none)
if grep -Eq '^(reqwest|sync_wrapper|ring|aws-lc-sys) ' <<<"$deps"; then
  echo "Unexpected dependency in V3 helper" >&2
  exit 1
fi
cargo build --locked --release --manifest-path "$helper/Cargo.toml" --bin anisette-server
git -C "$helper" apply --index --reverse "$patch"
trap - EXIT
bin="$CARGO_TARGET_DIR/release"
codesign --force --sign - "$bin/anisette-server"
export FERRY_HELPER_SHA256
FERRY_HELPER_SHA256=$(shasum -a 256 "$bin/anisette-server" | cut -d' ' -f1)
cargo test --locked --release
cargo build --locked --release
version=$(sed -n 's/^version="\(.*\)"/\1/p' Cargo.toml)
mkdir -p dist
stage=$(mktemp -d "$CARGO_TARGET_DIR/ferry-app.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Ferry.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/ferry" "$app/Contents/MacOS/Ferry"
cp "$bin/anisette-server" "$app/Contents/MacOS/"
cp icons/Ferry.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/Ferry-LICENSE"
cp "$helper/LICENSE" "$app/Contents/Resources/Anisette-LICENSE"
cp "$helper/THIRD_PARTY_NOTICES.md" "$app/Contents/Resources/Anisette-NOTICES.md"
cp "$helper/crates/adi-android/LICENSE-MIT-Anisette.py" "$app/Contents/Resources/Anisette-MIT.txt"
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
[[ "$(shasum -a 256 "$app/Contents/MacOS/anisette-server" | cut -d' ' -f1)" == "$FERRY_HELPER_SHA256" ]]
ditto -c -k --keepParent "$app" "$stage/Ferry.zip"
mv "$stage/Ferry.zip" "dist/Ferry-$version-macOS-arm64.zip"
