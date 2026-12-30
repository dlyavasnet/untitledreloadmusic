#!/bin/sh
# Builds the macOS app and swaps in the signed bundle at its permanent path.
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
name="$(plutil -extract CFBundleExecutable raw -o - bundle/Info.plist)"
build_stage="$(mktemp -d "target/.mono-build.XXXXXXXX")"
app="$build_stage/$name.app"
helper="$app/Contents/Helpers/Spotify Playback.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$helper/Contents/MacOS"
cp bundle/untitled.icns "$app/Contents/Resources/untitled.icns"
cp vendor/zapret-tpws/LICENSE.txt "$app/Contents/Resources/zapret-LICENSE.txt"
for lang in bundle/*.lproj; do
    cp -R "$lang" "$app/Contents/Resources/"
    mkdir -p "$helper/Contents/Resources"
    cp -R "$lang" "$helper/Contents/Resources/"
done
cp bundle/Info.plist "$app/Contents/Info.plist"
cp target/release/mono "$app/Contents/MacOS/$name"
cp bundle/SpotifyPlayback.plist "$helper/Contents/Info.plist"
cp target/release/mono "$helper/Contents/MacOS/spotify-playback"
codesign --force --sign - "$helper"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
target_app="target/$name.app"
if [ -d "$target_app" ]; then
    build_backup="$(mktemp -d "${TMPDIR:-/tmp}/mono-before-build.XXXXXXXX")"
    mv "$target_app" "$build_backup/Previous build.app.backup"
    if ! mv "$app" "$target_app"; then
        mv "$build_backup/Previous build.app.backup" "$target_app"
        exit 1
    fi
else
    mv "$app" "$target_app"
fi
rmdir "$build_stage"

mkdir -p "$HOME/Applications"
installed="$HOME/Applications/$name.app"
stage="$(mktemp -d "$HOME/Applications/.mono-update.XXXXXXXX")"
ditto "$target_app" "$stage/$name.app"
codesign --verify --deep --strict "$stage/$name.app"
if [ -d "$installed" ]; then
    backup="$(mktemp -d "${TMPDIR:-/tmp}/mono-before-update.XXXXXXXX")"
    mv "$installed" "$backup/Previous bundle.app.backup"
    if ! mv "$stage/$name.app" "$installed"; then
        mv "$backup/Previous bundle.app.backup" "$installed"
        exit 1
    fi
else
    mv "$stage/$name.app" "$installed"
fi
rmdir "$stage"
echo "Готово: $installed"
