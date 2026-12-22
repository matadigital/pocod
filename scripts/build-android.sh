#!/usr/bin/env bash
set -euo pipefail

# Cross-compile `pocod` for POCO X7 Pro (aarch64-linux-android).
# Works on macOS (Apple Silicon / Intel) and Linux once Android NDK + cargo-ndk are installed.

API_LEVEL="${ANDROID_API_LEVEL:-35}"
TARGET="aarch64-linux-android"

if ! command -v cargo-ndk >/dev/null 2>&1; then
    echo "error: cargo-ndk is not installed. Run: cargo install cargo-ndk" >&2
    exit 1
fi

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "error: ANDROID_NDK_HOME is not set. Point it to your Android NDK directory." >&2
    echo "  macOS example: export ANDROID_NDK_HOME=\"\$HOME/Library/Android/sdk/ndk/<version>\"" >&2
    echo "  Linux example: export ANDROID_NDK_HOME=\"\$ANDROID_HOME/ndk/<version>\"" >&2
    exit 1
fi

echo "==> Ensuring Rust target ${TARGET} is installed..."
rustup target add "${TARGET}"

echo "==> Building pocod (release, API ${API_LEVEL}, ${TARGET})..."
cargo ndk -t arm64-v8a --platform "${API_LEVEL}" build --release --bin pocod

OUT_BIN="target/${TARGET}/release/pocod"
if [[ -f "${OUT_BIN}" ]]; then
    echo "==> Build complete:"
    ls -lh "${OUT_BIN}"
fi
