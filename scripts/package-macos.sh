#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "Run this packaging script on macOS." >&2
    exit 1
fi
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release --bin brrr-app
mkdir -p dist/BRRR.app/Contents/MacOS
cp "$CARGO_TARGET_DIR/release/brrr-app" dist/BRRR.app/Contents/MacOS/BRRR
chmod +x dist/BRRR.app/Contents/MacOS/BRRR
cat >dist/BRRR.app/Contents/Info.plist <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>BRRR</string>
    <key>CFBundleDisplayName</key><string>BRRR Asset Studio</string>
    <key>CFBundleIdentifier</key><string>app.brrr.assetstudio</string>
    <key>CFBundleExecutable</key><string>BRRR</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>CFBundleShortVersionString</key><string>0.0.1</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint dist/BRRR.app/Contents/Info.plist
codesign --force --sign - dist/BRRR.app
echo "Built $PWD/dist/BRRR.app"
