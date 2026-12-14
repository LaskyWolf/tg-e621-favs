#!/usr/bin/env bash
# Builds TDLib from source into ./tdlib, the folder cargo links against.
# The commit must match the TDLib version of the vendored tdlib-rs (TDLIB_VERSION in vendor/tdlib-rs/tdlib-rs/build.rs).
set -euo pipefail

TDLIB_COMMIT=d18edaa2992e9caf2968d44b5fb8bec52ebd1e66
TDLIB_VERSION=1.8.71

root="$(cd "$(dirname "$0")/.." && pwd)"
source_dir="$root/.tdlib-build/td"
install_dir="$root/tdlib"

for tool in git cmake gperf c++ make; do
    if ! command -v "$tool" >/dev/null; then
        echo "Missing $tool. On Arch/CachyOS: sudo pacman -S --needed git cmake gperf gcc make openssl zlib" >&2
        exit 1
    fi
done

if [[ ! -d "$source_dir/.git" ]]; then
    git clone https://github.com/tdlib/td.git "$source_dir"
fi
git -C "$source_dir" fetch --quiet origin "$TDLIB_COMMIT"
git -C "$source_dir" checkout --quiet "$TDLIB_COMMIT"
if ! grep -q "project(TDLib VERSION $TDLIB_VERSION " "$source_dir/CMakeLists.txt"; then
    echo "Commit $TDLIB_COMMIT is not TDLib $TDLIB_VERSION." >&2
    exit 1
fi

cmake -S "$source_dir" -B "$source_dir/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$install_dir"
cmake --build "$source_dir/build" --target install --parallel "$(nproc)"
echo "TDLib $TDLIB_VERSION installed in $install_dir"
