# Dev loop (Windows/Git Bash): build libmain.so, package the APK, install on the adb device,
# launch, then dump hp2.log and any crash log. Usage: android_dev_run.sh [wait_seconds] [crash_lines]
# Needs the prebuilt SDL2/OpenAL in out/android (see Docs/ANDROID_PORT_HANDOFF.md).
set -e
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR="$TEMP/hp2-target"; NDKBIN="$LOCALAPPDATA/Android/Sdk/ndk/27.1.12297006/toolchains/llvm/prebuilt/windows-x86_64/bin"; OUT="$(pwd -W)/out/android"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDKBIN/aarch64-linux-android26-clang.cmd" CC_aarch64_linux_android="$NDKBIN/aarch64-linux-android26-clang.cmd" AR_aarch64_linux_android="$NDKBIN/llvm-ar.exe"
export CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f%s\x1f%s\x1f%s\x1f%s' "-Lnative=$OUT/build-sdl" "-Lnative=$OUT/build-al" "-lSDL2" "-lopenal" "-Clink-arg=-Wl,-z,max-page-size=16384")
cargo build --release --target aarch64-linux-android -p hp2-android 2>&1 | grep -E "^error|Finished" -A6 | head
J=Android/app/src/main/jniLibs/arm64-v8a; "$NDKBIN/llvm-strip.exe" --strip-debug -o $J/libmain.so "$TEMP/hp2-target/aarch64-linux-android/release/libmain.so"
cd Android && export JAVA_HOME="C:/Program Files/Android/Android Studio/jbr" && "$(ls -d ~/.gradle/wrapper/dists/gradle-8.14.3-bin/*/gradle-8.14.3)/bin/gradle.bat" assembleDebug --no-daemon -q 2>&1 | grep -E "FAIL|error" || true
export MSYS_NO_PATHCONV=1; ADB="$LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe"
"$ADB" install -r app/build/outputs/apk/debug/app-debug.apk | tail -1
"$ADB" shell am force-stop com.hp2.game; "$ADB" shell "run-as com.hp2.game rm -rf files/.local/share/harry-potter-2/Logs"
"$ADB" shell am start -n com.hp2.game/.SetupActivity >/dev/null; sleep ${1:-30}
"$ADB" shell cat /sdcard/Android/data/com.hp2.game/files/hp2.log | head -20
echo pid: $("$ADB" shell pidof com.hp2.game)
"$ADB" shell "run-as com.hp2.game sh -c 'cat files/.local/share/harry-potter-2/Logs/crash-*.log 2>/dev/null'" | grep -v "^DevKill" | head -${2:-60}
