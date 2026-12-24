#!/usr/bin/env bash
# Wrap a macOS binary from build.sh as a signed LookoutEX.app, zipped into $TOOLS/dist.
# usage: packaging/mac_bundle.sh x64|arm64
# The signature is ad hoc: Apple Silicon runs nothing unsigned, and only a paid
# Apple account could give a better one.
set -euo pipefail
cd "$(dirname "$0")/.."
TOOLS="${TOOLS:-$HOME/.cache/lookoutex-build}"
case "$1" in x64) arch=x86_64 name=intel ;; arm64) arch=aarch64 name=apple-silicon ;; *) exit 2 ;; esac
binary="${CARGO_TARGET_DIR:-$TOOLS/target}/$arch-apple-darwin/release/lookoutex"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
zip="$TOOLS/dist/LookoutEX-$version-macos-$name.zip"

work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
app="$work/LookoutEX.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$TOOLS/dist"
install -m 755 "$binary" "$app/Contents/MacOS/lookoutex"
# macOS picks some behaviour by the SDK an app names. Zig always writes its own
# newest; GPUI is known to work as built with 26.5.
python3 - "$app/Contents/MacOS/lookoutex" <<'PYTHON'
import struct, sys
with open(sys.argv[1], "r+b") as f:
    data = f.read(1 << 16)
    at, patched = 32, 0
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        command, size = struct.unpack_from("<II", data, at)
        if command == 0x32:  # LC_BUILD_VERSION: platform, minos, sdk
            f.seek(at + 16)
            f.write(struct.pack("<I", 26 << 16 | 5 << 8))
            patched += 1
        at += size
    assert patched == 1
PYTHON
install -m 644 app/assets/icon.icns "$app/Contents/Resources/icon.icns"
printf 'APPL????' > "$app/Contents/PkgInfo"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>LookoutEX</string>
	<key>CFBundleName</key>
	<string>LookoutEX</string>
	<key>CFBundleExecutable</key>
	<string>lookoutex</string>
	<key>CFBundleIdentifier</key>
	<string>dev.lookoutex.app</string>
	<key>CFBundleIconFile</key>
	<string>icon</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.video</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSCameraUsageDescription</key>
	<string>LookoutEX records your camera into your timelapses.</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
	<key>NSSupportsAutomaticTermination</key>
	<false/>
</dict>
</plist>
PLIST

# No hardened runtime, so the camera needs no entitlement.
"$TOOLS/codesign/rcodesign" sign "$app"
# Its `verify` only understands signatures made with a certificate.
"$TOOLS/codesign/rcodesign" print-signature-info "$app/Contents/MacOS/lookoutex" > "$work/signature"
grep -q 'flags: CodeSignatureFlags(ADHOC)' "$work/signature"
grep -q 'identifier: dev.lookoutex.app$' "$work/signature"
rm -f "$zip"
(cd "$work" && python3 -m zipfile -c "$zip" LookoutEX.app)
echo "$zip"
