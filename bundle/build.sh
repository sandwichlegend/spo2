#!/bin/sh
# Builds dist/SpO2.app. Set SIGN_IDENTITY to sign with a certificate; the default is an ad-hoc
# signature, which runs on this Mac but not past Gatekeeper on another one.
# With --install it moves the app to /Applications, and reopens SpO2 if it was running.
set -eu
case "${1:-}" in
  "" | --install) ;;
  *) echo "usage: bundle/build.sh [--install]" >&2; exit 2 ;;
esac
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

[ "${1:-}" = --install ] || exit 0

installed=/Applications/SpO2.app
# Only these two copies quit. One running from anywhere else is somebody's test.
running=$(swift - "$installed" "$PWD/$app" <<'SWIFT'
import AppKit
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "dev.spo2.SpO2")
    .filter { CommandLine.arguments.dropFirst().contains($0.bundleURL?.path ?? "") }
apps.forEach { $0.terminate() }
for _ in 0..<50 where apps.contains(where: { kill($0.processIdentifier, 0) == 0 }) { usleep(200_000) }
if apps.contains(where: { kill($0.processIdentifier, 0) == 0 }) { exit(1) }
print(apps.count)
SWIFT
) || { echo "SpO2 did not quit, so $installed is unchanged" >&2; exit 1; }
rm -rf "$installed"
mv "$app" "$installed"
echo "Installed $installed"
[ "$running" = 0 ] || open -g "$installed"
