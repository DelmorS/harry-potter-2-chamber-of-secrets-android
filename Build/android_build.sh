#!/usr/bin/env bash
# Builds the Android arm64 APK: SDL2 + OpenAL Soft (pinned commits from
# ThirdParty/sources.json) via the NDK, libmain.so from crates/hp2-android,
# then Gradle packs Android/. Output: Android/app/build/outputs/apk/debug/.
# Requires: Android SDK + NDK 27, cmake, ninja, rustup target aarch64-linux-android,
# JDK 17+ (Android Studio's jbr works) and Gradle 8.13+ on PATH or GRADLE_BIN.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SDK="${ANDROID_HOME:-${LOCALAPPDATA:-$HOME}/Android/Sdk}"
NDK="${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/27.* | tail -1)}"
HOST=$(ls "$NDK/toolchains/llvm/prebuilt")
NDKBIN="$NDK/toolchains/llvm/prebuilt/$HOST/bin"
CLANG="$NDKBIN/aarch64-linux-android26-clang"; [ -f "$CLANG.cmd" ] && CLANG="$CLANG.cmd"
OUT="$ROOT/out/android"; DEPS="$OUT/deps"; J="$ROOT/Android/app/src/main/jniLibs/arm64-v8a"
mkdir -p "$DEPS" "$J"
fetch() { # name url commit
  [ -d "$DEPS/$1/.git" ] || { mkdir -p "$DEPS/$1"; git -C "$DEPS/$1" init -q; git -C "$DEPS/$1" remote add origin "$2"; }
  git -C "$DEPS/$1" fetch -q --depth 1 origin "$3"; git -C "$DEPS/$1" checkout -q FETCH_HEAD
}
fetch SDL https://github.com/libsdl-org/SDL.git 5d249570393f7a37e037abf22cd6012a4cc56a71
fetch openal-soft https://github.com/kcat/openal-soft.git b2c48f7718ef3fcf67921a8b6534c4914e328970
COMMON=(-G Ninja -DCMAKE_TOOLCHAIN_FILE="$NDK/build/cmake/android.toolchain.cmake" -DANDROID_ABI=arm64-v8a
  -DANDROID_PLATFORM=android-26 -DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON -DCMAKE_BUILD_TYPE=Release -DCMAKE_POLICY_VERSION_MINIMUM=3.5)
cmake -S "$DEPS/SDL" -B "$OUT/build-sdl" "${COMMON[@]}" -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TEST=OFF -DSDL_TESTS=OFF -DSDL2_DISABLE_INSTALL=ON
cmake --build "$OUT/build-sdl"
# NDK 27's libc++ cannot build OpenAL Soft's C++20 modules.
cmake -S "$DEPS/openal-soft" -B "$OUT/build-al" "${COMMON[@]}" -DALSOFT_ENABLE_MODULES=OFF -DLIBTYPE=SHARED \
  -DALSOFT_UTILS=OFF -DALSOFT_EXAMPLES=OFF -DALSOFT_TESTS=OFF -DALSOFT_INSTALL=OFF
cmake --build "$OUT/build-al"
SDLDIR="$OUT/build-sdl"; ALDIR="$OUT/build-al"
command -v cygpath >/dev/null && { SDLDIR=$(cygpath -m "$SDLDIR"); ALDIR=$(cygpath -m "$ALDIR"); }
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CLANG" CC_aarch64_linux_android="$CLANG" AR_aarch64_linux_android="$NDKBIN/llvm-ar"
export CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f%s\x1f%s\x1f%s\x1f%s' "-Lnative=$SDLDIR" "-Lnative=$ALDIR" -lSDL2 -lopenal "-Clink-arg=-Wl,-z,max-page-size=16384")
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/out/android/cargo}"
(cd "$ROOT" && cargo build --release --target aarch64-linux-android -p hp2-android)
"$NDKBIN/llvm-strip" --strip-debug -o "$J/libmain.so" "$CARGO_TARGET_DIR/aarch64-linux-android/release/libmain.so"
cp "$OUT/build-sdl/libSDL2.so" "$OUT/build-al/libopenal.so" "$J/"
"$NDKBIN/llvm-strip" --strip-unneeded "$J/libSDL2.so" "$J/libopenal.so"
# .properties treats backslashes as escapes: write C:/... on Windows.
SDKPROP="$SDK"; command -v cygpath >/dev/null && SDKPROP=$(cygpath -m "$SDK")
printf 'sdk.dir=%s\n' "$SDKPROP" > "$ROOT/Android/local.properties"
(cd "$ROOT/Android" && "${GRADLE_BIN:-gradle}" assembleDebug)
