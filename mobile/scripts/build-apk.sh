#!/usr/bin/env bash
# Builds the Android app and packs a signed, installable APK.
#
#   scripts/build-apk.sh            # build + APK
#   scripts/build-apk.sh check      # type-check only (fast iteration)
#   scripts/build-apk.sh --release  # optimized build
#
# Everything it needs is installed by scripts/install-toolchain.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SDK="${ANDROID_SDK_ROOT:-$HOME/android-sdk}"
NDK="${ANDROID_NDK_HOME:-$SDK/ndk/27.0.12077973}"
NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
API=26
TARGET=aarch64-linux-android
ABI=arm64-v8a
BUILD_TOOLS="$SDK/build-tools/35.0.0"
PLATFORM_JAR="$SDK/platforms/android-35/android.jar"

MODE=apk
PROFILE=dev
CARGO_ARGS=()
for arg in "$@"; do
  case "$arg" in
    check) MODE=check ;;
    --release) PROFILE=release ;;
    *) CARGO_ARGS+=("$arg") ;;
  esac
done

export ANDROID_NDK_HOME="$NDK"
export ANDROID_NDK_ROOT="$NDK"
export CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API}-clang"
export CXX_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API}-clang++"
export AR_aarch64_linux_android="$NDK_BIN/llvm-ar"
export RANLIB_aarch64_linux_android="$NDK_BIN/llvm-ranlib"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
# Android 15 devices may use 16 KB memory pages; unaligned native libs
# cannot be loaded there.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
export PATH="$HOME/.cargo/bin:$PATH"

# rquickjs-sys generates its C bindings with libclang (no Android ones ship).
if [ -z "${LIBCLANG_PATH:-}" ]; then
  found="$(ls /usr/lib/llvm-*/lib/libclang.so 2>/dev/null | head -1 || true)"
  [ -n "$found" ] && export LIBCLANG_PATH="$(dirname "$found")"
fi
SYSROOT="$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot"
export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$SYSROOT -isystem $SYSROOT/usr/include/aarch64-linux-android -isystem $SYSROOT/usr/include -D__ANDROID_API__=$API"

cd "$ROOT"

if [ "$MODE" = check ]; then
  cargo check -p opentern-android --target "$TARGET" "${CARGO_ARGS[@]}"
  exit 0
fi

cargo build -p opentern-android --target "$TARGET" --profile "$PROFILE" "${CARGO_ARGS[@]}"

if [ "$PROFILE" = release ]; then
  SO="target/$TARGET/release/libopentern_android.so"
else
  SO="target/$TARGET/debug/libopentern_android.so"
fi
[ -f "$SO" ] || { echo "missing $SO" >&2; exit 1; }

OUT="$ROOT/build"
rm -rf "$OUT"
mkdir -p "$OUT/apk/lib/$ABI"
cp "$SO" "$OUT/apk/lib/$ABI/"
"$NDK_BIN/llvm-strip" --strip-unneeded "$OUT/apk/lib/$ABI/libopentern_android.so"
# Android does not ship libc++ for apps; the NDK's shared copy must travel
# in the APK (Luau, QuickJS and parts of the toolchain link against it).
cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$TARGET/libc++_shared.so" \
  "$OUT/apk/lib/$ABI/"

"$BUILD_TOOLS/aapt2" compile --dir "$ROOT/res" -o "$OUT/resources.zip"
"$BUILD_TOOLS/aapt2" link \
  -o "$OUT/unsigned.apk" \
  -I "$PLATFORM_JAR" \
  --manifest "$ROOT/AndroidManifest.xml" \
  --min-sdk-version "$API" \
  --target-sdk-version 35 \
  --version-code 1 \
  --version-name 0.3.22 \
  "$OUT/resources.zip"

(cd "$OUT/apk" && zip -q -u "$OUT/unsigned.apk" "lib/$ABI/libopentern_android.so" "lib/$ABI/libc++_shared.so")
"$BUILD_TOOLS/zipalign" -p -f 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"

KEYSTORE="$ROOT/.debug.keystore"
if [ ! -f "$KEYSTORE" ]; then
  keytool -genkeypair -keystore "$KEYSTORE" -alias androiddebugkey \
    -storepass android -keypass android -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Android Debug,O=Android,C=US" >/dev/null
fi

"$BUILD_TOOLS/apksigner" sign \
  --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
  --out "$ROOT/opentern.apk" "$OUT/aligned.apk"
"$BUILD_TOOLS/apksigner" verify "$ROOT/opentern.apk"

echo
echo "APK: $ROOT/opentern.apk"
ls -lh "$ROOT/opentern.apk"
