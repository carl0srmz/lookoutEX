#!/usr/bin/env bash
# Wrap a binary from build.sh in an AppImage: one file for any distribution.
# usage: packaging/appimage.sh x64|arm64
set -euo pipefail
cd "$(dirname "$0")/.."
TOOLS="${TOOLS:-$HOME/.cache/lookoutex-build}"
root="$TOOLS/root"
case "$1" in
x64) arch=x86_64; sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
arm64) arch=aarch64; sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
*) exit 2 ;;
esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
bin="${CARGO_TARGET_DIR:-$TOOLS/target}/$arch-unknown-linux-gnu/release/lookoutex"
libs="$TOOLS/fallback/usr/lib/$arch-linux-gnu" # Debian 11's, for its old glibc

runtime="$TOOLS/runtime-20251108-$arch"
echo "$sum  $runtime" | sha256sum -c --quiet 2>/dev/null ||
  curl -fsSL -o "$runtime" "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch"
echo "$sum  $runtime" | sha256sum -c --quiet

dir=$(mktemp -d); trap 'rm -rf "$dir"' EXIT; chmod 755 "$dir"
install -Dm755 "$bin" "$dir/usr/bin/lookoutex"
install -Dm644 app/assets/icon.png "$dir/lookoutex.png"
ln -s lookoutex.png "$dir/.DirIcon"
install -Dm644 LICENCE "$dir/usr/share/licenses/lookoutex/LICENCE"
cat > "$dir/lookoutex.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=LookoutEX
Comment=Record your screen and webcam as a timelapse
Exec=lookoutex
Icon=lookoutex
Terminal=false
Categories=AudioVideo;Video;
StartupWMClass=lookoutex
DESKTOP

# Everything the binary needs beyond glibc and the graphics stack, each in a folder of its own so
# AppRun can offer just the ones a system lacks.
bundle() {
  local lib
  for lib in $(readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'); do
    case "$lib" in ld-linux*|libgbm.so.*|libc.so.*|libm.so.*|libdl.so.*|libpthread.so.*|librt.so.*|libresolv.so.*) continue ;; esac
    [ -e "$dir/usr/lib/$lib" ] && continue
    install -Dm644 "$libs/$lib" "$dir/usr/lib/$lib/$lib"
    bundle "$libs/$lib"
  done
}
bundle "$bin"
# This one reads the other's private structures, so they only work as a pair.
ln -s ../libxkbcommon.so.0/libxkbcommon.so.0 "$dir/usr/lib/libxkbcommon-x11.so.0/"

cat > "$dir/AppRun" <<'APPRUN'
#!/bin/sh
# The system's own libraries come first; bundled ones only stand in for those
# it lacks. The app puts LD_LIBRARY_PATH back for the programs it opens.
here=$(dirname "$(readlink -f "$0")")
bin=$here/usr/bin/lookoutex
export LOOKOUTEX_LD_LIBRARY_PATH="${LD_LIBRARY_PATH-}"
for _ in 1 2 3; do
  missing=$(LD_TRACE_LOADED_OBJECTS=1 "$bin" 2>/dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p')
  [ -n "$missing" ] || break
  for lib in $missing; do
    export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$here/usr/lib/$lib"
  done
done
exec "$bin" "$@"
APPRUN
chmod 755 "$dir/AppRun"

mkdir -p "$TOOLS/dist"
out="$TOOLS/dist/LookoutEX-$version-linux-$1.AppImage"
rm -f "$dir.squashfs"
"$root/usr/bin/mksquashfs" "$dir" "$dir.squashfs" -root-owned -noappend -comp zstd -Xcompression-level 19 -b 256K -quiet -no-progress
cat "$runtime" "$dir.squashfs" > "$out"
rm "$dir.squashfs"
chmod 755 "$out"
echo "$out"
