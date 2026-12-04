#!/usr/bin/env bash
# Rust's Windows GNU target names the GCC runtimes. Link the corresponding
# native LLVM runtimes when using LLVM-MinGW.
set -euo pipefail
toolchain="${BITPATH_LLVM_MINGW:?Set BITPATH_LLVM_MINGW to the extracted LLVM-MinGW directory}"
compiler="$toolchain/bin/x86_64-w64-mingw32-gcc"
libraries="$toolchain/x86_64-w64-mingw32/lib"
builtins=$("$compiler" -print-libgcc-file-name)
args=()
for arg in "$@"; do
  case "$arg" in
    -lgcc) args+=("$builtins") ;;
    -lgcc_eh) args+=("$libraries/libunwind.a") ;;
    -lc++) args+=("$libraries/libc++.a") ;;
    *) args+=("$arg") ;;
  esac
done
exec "$compiler" "${args[@]}"
