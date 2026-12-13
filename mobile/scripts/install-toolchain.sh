#!/usr/bin/env bash
# Installs everything needed to build the Android app:
#   Rust + aarch64-linux-android target, Android cmdline-tools/SDK/NDK, JDK.
# Safe to re-run; each step is skipped when it is already there.
set -uo pipefail

SDK_ROOT="${ANDROID_SDK_ROOT:-$HOME/android-sdk}"
NDK_VERSION="${NDK_VERSION:-27.0.12077973}"
BUILD_TOOLS="${BUILD_TOOLS:-35.0.0}"
PLATFORM="${PLATFORM:-android-35}"
CMDLINE_ZIP="commandlinetools-linux-11076708_latest.zip"
CMDLINE_URL="https://dl.google.com/android/repository/$CMDLINE_ZIP"

say() { printf '\n==> %s\n' "$*"; }

say "system packages"
if command -v apt-get >/dev/null; then
  sudo apt-get update -y
  sudo apt-get install -y unzip zip pkg-config build-essential file curl ca-certificates
  # rquickjs-sys generates its C bindings with libclang (no Android ones ship).
  sudo apt-get install -y libclang-dev
  # sdkmanager needs a JDK; take whatever the distro offers (17+).
  sudo apt-get install -y openjdk-17-jdk-headless || sudo apt-get install -y default-jdk-headless
fi

say "rust"
if ! command -v cargo >/dev/null; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --default-toolchain stable --profile minimal
fi
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
rustup target add aarch64-linux-android x86_64-linux-android armv7-linux-androideabi

say "android cmdline-tools"
mkdir -p "$SDK_ROOT/cmdline-tools"
if [ ! -x "$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager" ]; then
  tmp="$(mktemp -d)"
  curl -fsSL "$CMDLINE_URL" -o "$tmp/cmdline-tools.zip"
  unzip -q "$tmp/cmdline-tools.zip" -d "$tmp"
  rm -rf "$SDK_ROOT/cmdline-tools/latest"
  mv "$tmp/cmdline-tools" "$SDK_ROOT/cmdline-tools/latest"
  rm -rf "$tmp"
fi

say "android sdk packages"
export ANDROID_SDK_ROOT="$SDK_ROOT"
export ANDROID_HOME="$SDK_ROOT"
yes | "$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null || true
"$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager" --install \
  "platform-tools" "platforms;$PLATFORM" "build-tools;$BUILD_TOOLS" "ndk;$NDK_VERSION"

say "done"
echo "ANDROID_SDK_ROOT=$SDK_ROOT"
echo "NDK=$SDK_ROOT/ndk/$NDK_VERSION"
