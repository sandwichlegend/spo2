#!/bin/sh
# Builds dist/SpO2.app. Set SIGN_IDENTITY to sign with a certificate; the default is an ad-hoc
# signature, which runs on this Mac but not past Gatekeeper on another one.
set -eu
cd "$(dirname "$0")/.."

(cd app && cargo build --release --locked)

app=dist/SpO2.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp bundle/Info.plist "$app/Contents/Info.plist"
cp app/target/release/spo2 "$app/Contents/MacOS/SpO2"

icons=$(mktemp -d)
swift bundle/icon.swift "$icons/SpO2.iconset"
iconutil --convert icns --output "$app/Contents/Resources/SpO2.icns" "$icons/SpO2.iconset"
rm -r "$icons"

codesign --force --options runtime --sign "${SIGN_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
echo "Built $app"
