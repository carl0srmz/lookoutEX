#!/usr/bin/env bash
# Make the Ubuntu 22.04 root (both architectures) that build.sh and appimage.sh use.
# usage, from the folder with ubuntu-base-22.04.5-base-amd64.tar.gz and an empty root/:
#   unshare --user --map-root-user --map-auto --mount --pid --fork bash setup-root.sh "$PWD"
set -e
cd "$1"
[ -e root/etc/os-release ] || tar xpf ubuntu-base-22.04.5-base-amd64.tar.gz -C root
cp /etc/resolv.conf root/etc/resolv.conf
cat > root/etc/apt/sources.list <<A
deb [arch=amd64] http://archive.ubuntu.com/ubuntu jammy main universe
deb [arch=amd64] http://archive.ubuntu.com/ubuntu jammy-updates main universe
deb [arch=arm64] http://ports.ubuntu.com/ubuntu-ports jammy main universe
deb [arch=arm64] http://ports.ubuntu.com/ubuntu-ports jammy-updates main universe
A
echo 'APT::Sandbox::User "root";' > root/etc/apt/apt.conf.d/99root
mount --rbind /dev root/dev; mount -t proc proc root/proc
chroot root /bin/bash -ec 'export DEBIAN_FRONTEND=noninteractive PATH=/usr/sbin:/usr/bin:/sbin:/bin
dpkg --add-architecture arm64; apt-get update -qq
P="libpipewire-0.3-dev libspa-0.2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-xfixes0-dev libxcb-render0-dev libxcb-xkb-dev libfontconfig-dev libfreetype-dev libgbm-dev libegl-dev libdrm-dev libc6-dev"
L=""; for p in $P; do L="$L $p:amd64 $p:arm64"; done
apt-get install -y -qq --no-install-recommends $L libc6:arm64 squashfs-tools qemu-user-static file nasm icnsutils imagemagick >/tmp/apt.log 2>&1 || { tail -30 /tmp/apt.log; exit 1; }
apt-get install -y -qq --no-install-recommends mesa-vulkan-drivers:arm64 libvulkan1:arm64 xvfb xdotool x11-apps openbox >>/tmp/apt.log 2>&1 || tail -20 /tmp/apt.log'
# The pipewire crates need newer headers than 22.04 has (0.3.48). The ABI is
# the same, so what they build still links to, and runs with, older libraries.
V=$(curl -fsSL http://deb.debian.org/debian/dists/bookworm/main/binary-amd64/Packages.xz | xz -dc | sed -n 's/^Filename: \(.*\/lib\(pipewire-0.3\|spa-0.2\)-dev_.*\)/\1/p')
for f in $V; do curl -fsSL -o root/tmp/h.deb http://deb.debian.org/debian/$f; chroot root dpkg-deb -x /tmp/h.deb /tmp/h; done
cp -r root/tmp/h/usr/include/pipewire-0.3 root/tmp/h/usr/include/spa-0.2 root/usr/include/
rm -rf root/tmp/h root/tmp/h.deb
# Libraries to bundle for systems without them: Debian 11's, as they run on glibc 2.31.
mkdir -p fallback
for a in amd64 arm64; do
  curl -fsSL https://deb.debian.org/debian/dists/bullseye/main/binary-$a/Packages.xz | xz -dc > root/tmp/pkgs
  for p in libpipewire-0.3-0 libxkbcommon0 libxkbcommon-x11-0 libxcb1 libxcb-xkb1 libxau6 libxdmcp6 libbsd0 libmd0; do
    set -- $(awk -v p="$p" '$1=="Package:"{on=($2==p)} on&&$1=="Filename:"{f=$2} on&&$1=="SHA256:"{s=$2} END{print f, s}' root/tmp/pkgs)
    curl -fsSL -o root/tmp/h.deb "https://deb.debian.org/debian/$1"; echo "$2  root/tmp/h.deb" | sha256sum -c --quiet
    chroot root dpkg-deb --fsys-tarfile /tmp/h.deb | tar xf - -C fallback ./usr/lib
  done
done
rm -f root/tmp/pkgs root/tmp/h.deb
