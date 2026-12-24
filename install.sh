#!/usr/bin/env sh
set -eu
cd "$(dirname "$0")"
cargo build --release -p lookoutex
bin="$HOME/.local/bin/lookoutex"
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/lookoutex" "$bin"
apps="$HOME/.local/share/applications"
mkdir -p "$apps"
cat > "$apps/lookoutex.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=LookoutEX
Comment=Record your screen and webcam as a timelapse
Exec=$bin
Icon=camera-video
Terminal=false
Categories=AudioVideo;Video;
StartupWMClass=lookoutex
DESKTOP
update-desktop-database "$apps" 2>/dev/null || true
echo "Installed $bin"
