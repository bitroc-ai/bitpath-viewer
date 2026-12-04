#!/usr/bin/env bash
# Build a Windows x64 installer on macOS or Linux with LLVM-MinGW and NSIS.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${BITPATH_LLVM_MINGW:?Set BITPATH_LLVM_MINGW to the extracted LLVM-MinGW UCRT directory}"
export BITPATH_LLVM_MINGW="$(cd "$BITPATH_LLVM_MINGW" && pwd)"
export PATH="$BITPATH_LLVM_MINGW/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$PWD/scripts/llvm-mingw-link.sh"
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export CMAKE_GENERATOR=Ninja
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-static"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
makensis="${MAKENSIS:-makensis}"

target=x86_64-pc-windows-gnu
version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
payload=$(mktemp -d)
trap 'rm -rf "$payload"' EXIT
mkdir -p "$PWD/dist"
cargo build --release --locked --target "$target"
cp "$CARGO_TARGET_DIR/$target/release/bitpath-viewer.exe" assets/bitpath.ico "$payload"
python3 scripts/package-deps.py windows "$target" "$payload" "$payload/Licenses"
mkdir -p "$payload/Licenses/LLVM-MinGW"
cp "$BITPATH_LLVM_MINGW/LICENSE.TXT" "$payload/Licenses/LLVM-MinGW/LLVM-LICENSE.TXT"
cp "$BITPATH_LLVM_MINGW"/x86_64-w64-mingw32/share/mingw32/COPYING* "$payload/Licenses/LLVM-MinGW"
out="$PWD/dist/BitPath-Viewer-$version-$target-Setup.exe"
"$makensis" -WX "-DPAYLOAD=$payload" "-DOUTFILE=$out" "-DVERSION=$version" scripts/installer.nsi
echo "$out"
