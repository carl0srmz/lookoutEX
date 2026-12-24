#!/usr/bin/env bash
# Build a release binary for one target from a Linux machine.
# usage: packaging/build.sh linux|windows|macos x64|arm64
# $TOOLS holds the toolchains: zig/, mingw/ (llvm-mingw), root/ (an Ubuntu
# 22.04 with the -dev packages of both architectures), tools/bin/cargo-zigbuild.
set -euo pipefail
cd "$(dirname "$0")/.."
TOOLS="${TOOLS:-$HOME/.cache/lookoutex-build}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$TOOLS/target}"
export PATH="$TOOLS/tools/bin:$TOOLS/zig:$PATH"
case "$2" in x64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) exit 2 ;; esac
# No paths from this machine in the binaries.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build ${RUSTFLAGS:-}"

case "$1" in
linux)
  target=$arch-unknown-linux-gnu; multi=$arch-linux-gnu; root="$TOOLS/root"
  # openh264 silently builds without its x86 SIMD when nasm is not on PATH.
  mkdir -p "$TOOLS/nasm"; ln -sf "$root/usr/bin/nasm" "$TOOLS/nasm/nasm"
  export PATH="$TOOLS/nasm:$PATH"; nasm -v >/dev/null
  export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_SYSROOT_DIR="$root"
  export PKG_CONFIG_LIBDIR="$root/usr/lib/$multi/pkgconfig:$root/usr/share/pkgconfig"
  # Named for the target so that zigbuild doesn't add zig's own libc headers.
  export "BINDGEN_EXTRA_CLANG_ARGS_${target//-/_}=--target=$target --sysroot=$root -I$root/usr/include/$multi"
  RUSTFLAGS+=" -L native=$root/usr/lib/$multi"
  # Runs on anything with glibc 2.31 (2020) or newer, though the libraries
  # linked to here want a newer one themselves.
  cargo-zigbuild rustc --release -p lookoutex --bin lookoutex --target "$target.2.31" -- -C link-arg=-Wl,--allow-shlib-undefined
  ;;
windows)
  target=$arch-pc-windows-gnullvm; export PATH="$TOOLS/mingw/bin:$PATH"
  upper=$(echo "$arch" | tr a-z A-Z)
  export "CARGO_TARGET_${upper}_PC_WINDOWS_GNULLVM_LINKER=$arch-w64-mingw32-clang"
  export "CC_${arch}_pc_windows_gnullvm=$arch-w64-mingw32-clang"
  export "CXX_${arch}_pc_windows_gnullvm=$arch-w64-mingw32-clang++"
  export "AR_${arch}_pc_windows_gnullvm=llvm-ar"
  export WINDRES="$arch-w64-mingw32-windres" CXXSTDLIB=static=c++
  # Self-contained: no runtime DLLs beside the exe.
  RUSTFLAGS+=" -C target-feature=+crt-static -L native=$TOOLS/mingw/$arch-w64-mingw32/lib"
  cargo build --release -p lookoutex --target "$target"
  ;;
macos)
  target=$arch-apple-darwin
  export SDKROOT="$TOOLS/macstubs" MACOSX_DEPLOYMENT_TARGET=11.0
  cargo zigbuild --release -p lookoutex --target "$target"
  ;;
*) exit 2 ;;
esac
