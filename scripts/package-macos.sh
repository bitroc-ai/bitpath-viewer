#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

case "$(uname -m)" in
  arm64) target=aarch64-apple-darwin ;;
  x86_64) target=x86_64-apple-darwin ;;
  *) echo "Unsupported macOS architecture" >&2; exit 1 ;;
esac
version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
dist="$PWD/dist"
work=$(mktemp -d)
stage="$work/payload"
volume="$work/volume"
mounted=false
cleanup() {
  if "$mounted"; then
    hdiutil detach "$volume" || return
  fi
  rm -rf "$work"
}
trap cleanup EXIT
app="$stage/BitPath Viewer.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$dist" "$volume"
cp assets/bitpath.icns "$contents/Resources/bitpath.icns"

export MACOSX_DEPLOYMENT_TARGET=11.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release --locked --target "$target"
cp "$CARGO_TARGET_DIR/$target/release/bitpath-viewer" "$contents/MacOS/bitpath-viewer"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>zh_CN</string>
  <key>CFBundleExecutable</key><string>bitpath-viewer</string>
  <key>CFBundleIdentifier</key><string>ai.bitroc.bitpath-viewer</string>
  <key>CFBundleIconFile</key><string>bitpath.icns</string>
  <key>CFBundleName</key><string>BitPath Viewer</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

python3 scripts/package-deps.py macos "$target" "$contents/Frameworks" "$contents/Resources/Licenses"
# All OpenSlide dependencies are contained inside the upstream universal dylib.
for mach in "$contents/MacOS/bitpath-viewer" "$contents/Frameworks/libopenslide.1.dylib"; do
  deps=$(otool -arch "$(uname -m)" -L "$mach" | awk 'NR > 1 { print $1 }')
  while IFS= read -r dependency; do
    case "$dependency" in
      ""|/usr/lib/*|/System/Library/*|@rpath/libopenslide.1.dylib|@loader_path/libopenslide.1.dylib) ;;
      *) echo "External dependency: $dependency" >&2; exit 1 ;;
    esac
  done <<< "$deps"
done

identity="${BITPATH_CODESIGN_IDENTITY:--}"
sign_args=(--force --sign "$identity")
if [ "$identity" != "-" ]; then sign_args+=(--timestamp --options runtime); fi
codesign "${sign_args[@]}" "$contents/Frameworks/libopenslide.1.dylib"
codesign "${sign_args[@]}" "$app"
codesign --verify --deep --strict "$app"
ln -s /Applications "$stage/Applications"
cp assets/bitpath.icns "$stage/.VolumeIcon.icns"
dmg="$dist/BitPath-Viewer-$version-$target.dmg"
writable="$work/writable.dmg"
hdiutil create -volname "BitPath Viewer" -srcfolder "$stage" -format UDRW "$writable"
hdiutil attach -nobrowse -mountpoint "$volume" "$writable"
mounted=true
SetFile -a C "$volume"
hdiutil detach "$volume"
mounted=false
hdiutil convert -ov "$writable" -format UDZO -o "$dmg"
installed="$dist/BitPath Viewer.app"
if [ -e "$installed" ]; then
  backup="$stage/previous.app"
  mv "$installed" "$backup"
  if ! mv "$app" "$installed"; then mv "$backup" "$installed"; exit 1; fi
else
  mv "$app" "$installed"
fi
echo "$dmg"
