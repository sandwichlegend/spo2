#!/bin/sh
# Builds dist/SpO2.app. Set SIGN_IDENTITY to sign with a certificate; the default is an ad-hoc
# signature, which runs on this Mac but not past Gatekeeper on another one.
set -eu
cd "$(dirname "$0")/.."

if [ -n "${BLOOD:-}" ]; then
    blood=$BLOOD
elif [ -e "$HOME/.blood/bin/blood" ]; then
    blood=$HOME/.blood/bin/blood
else
    blood=blood
fi

(cd app && cargo build --release --locked)

app=dist/SpO2.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
cp bundle/Info.plist "$app/Contents/Info.plist"
cp app/target/release/spo2 "$app/Contents/MacOS/SpO2"
(cd engine && "$blood" build engine.main --release -o "../$app/Contents/Helpers/spo2")

icons=$(mktemp -d)
swift bundle/icon.swift "$icons/SpO2.iconset"
iconutil --convert icns --output "$app/Contents/Resources/SpO2.icns" "$icons/SpO2.iconset"
rm -r "$icons"

sign=${SIGN_IDENTITY:--}
codesign --force --options runtime --identifier dev.spo2.server --sign "$sign" "$app/Contents/Helpers/spo2"
codesign --force --options runtime --sign "$sign" "$app"
codesign --verify --strict "$app"
echo "Built $app"
