#!/bin/sh
# Builds the Windows version on a Mac: ./build-windows.sh [folder]
# Programs found in $TOOLS (mpv.exe, yt-dlp.exe, ffmpeg.exe) are put beside it.
set -eu
cd "$(dirname "$0")"
target=x86_64-pc-windows-gnu
out="${1:-target/windows}"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
# Panic messages must not carry the paths of this computer.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build ${RUSTFLAGS:-}"
cargo build --release --locked --target "$target"
mkdir -p "$out/tools"
cp "target/$target/release/mono.exe" "$out/Untitled Reload.exe"
loader="$(find "target/$target/release/build" -path '*/x64/WebView2Loader.dll' | head -1)"
cp "$loader" "$out/WebView2Loader.dll"
if [ -n "${TOOLS:-}" ]; then
    cp "$TOOLS"/*.exe "$out/tools/"
fi
echo "Готово: $out"
