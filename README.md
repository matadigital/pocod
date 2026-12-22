# pocod

Non-root (`uid 2000`) Rust background daemon optimizer for **POCO X7 Pro** (HyperOS, non-LTPO AMOLED 120Hz, Dimensity 8400 Ultra). Runs via ADB Shell or Shizuku without unlocking the bootloader or rooting, preserving banking/e-wallet app compatibility.

## Workspace Layout

```text
pocod/
├── Cargo.toml
├── config.example.toml
├── scripts/build-android.sh
├── crates/
│   ├── pocod-config/   # TOML config schema, validation & mtime hot-reload
│   ├── pocod-sys/      # SystemBackend trait, ShellBackend & MockBackend
│   ├── pocod-display/  # Adaptive refresh rate controller (60Hz/120Hz + debounce)
│   ├── pocod-thermal/  # Battery temp hysteresis & protected force-stop guard
│   ├── pocod-debloat/  # Audit, dry-run, OTA re-check & selective restore
│   └── pocod-ipc/      # Unix Domain Socket NDJSON protocol
└── apps/
    └── pocod-daemon/   # Single binary: daemon loop, rotating logger, signal handler & CLI
```

## Cross-Compile for Android (`aarch64-linux-android`)

### macOS Setup

```bash
rustup target add aarch64-linux-android
cargo install cargo-ndk
export ANDROID_NDK_HOME="$HOME/Library/Android/sdk/ndk/<version>"
./scripts/build-android.sh
```

Override API level if needed (default `35` for Android 15 / HyperOS 2):

```bash
ANDROID_API_LEVEL=34 ./scripts/build-android.sh
```

## Deploy & Smoke Test

```bash
adb push target/aarch64-linux-android/release/pocod /data/local/tmp/pocod
adb push config.example.toml /data/local/tmp/config.toml
adb shell chmod +x /data/local/tmp/pocod

# Dry-run debloat audit (makes no changes)
adb shell /data/local/tmp/pocod debloat --dry-run --config /data/local/tmp/config.toml

# Start daemon in background
adb shell "nohup /data/local/tmp/pocod daemon --config /data/local/tmp/config.toml >/dev/null 2>&1 &"

# Control & inspect via IPC
adb shell /data/local/tmp/pocod status
adb shell /data/local/tmp/pocod profile gaming
adb shell /data/local/tmp/pocod profile balanced
adb shell /data/local/tmp/pocod reload

# Check memory / CPU footprint
adb shell "top -n 1 -b | grep pocod"

# Safe stop & full rollback
adb shell /data/local/tmp/pocod stop
adb shell /data/local/tmp/pocod restore --config /data/local/tmp/config.toml
```

## Local Development & Tests

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --bin pocod
```
