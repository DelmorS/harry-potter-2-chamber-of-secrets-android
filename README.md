# Harry Potter and the Chamber of Secrets — Android port (experimental)

An **experimental Android (arm64) port** of the 2002 PC game, built on the all-Rust engine
reimplementation from
[cefege/harry-potter-2-chamber-of-secrets-pc](https://github.com/cefege/harry-potter-2-chamber-of-secrets-pc).
The engine renders with Vulkan through `wgpu`, runs inside an SDL2 activity, and adds touch
controls, gamepad support and a setup screen for phones.

**You need your own copy of the original PC game.** This repository contains no maps, sounds,
textures, music, icons or other game data. You import your installed copy once and copy the
result to the phone (see below). Prebuilt APKs are not provided.

| Gameplay with touch controls | In-game folio (pause menu) |
|---|---|
| ![Harry casting in a dungeon room, with the on-screen stick, cast, jump, map, potion and pause buttons](Screenshots/Screenshot1.jpg) | ![The folio menu over the paused game on a wide phone screen](Screenshots/Screenshot2.jpg) |

## Status

Tested on one phone (Android 17, Snapdragon/Adreno 750, Vulkan 1.3) with a USB gamepad.
The story can be played from the start menu: new game, save slots, levels, cutscenes, duels,
broom and Quidditch. Expect rough edges:

- arm64-v8a only, Android 8.0 (API 26) or later, Vulkan required; the APK is debug-signed.
- MSAA is forced off on Android (it renders the world black on Adreno).
- Only checked on Adreno; other GPUs (Mali, Xclipse, PowerVR) are untested.
- Development notes, findings and open issues: [Docs/ANDROID_PORT_HANDOFF.md](Docs/ANDROID_PORT_HANDOFF.md).

Changes compared with upstream: the `crates/hp2-android` crate (`libmain.so`), the `Android/`
Gradle project, the build scripts below, and Android fixes in the shared crates (touch and
gamepad input, case-insensitive file lookup, Vulkan surface handling, window-sized viewport,
start menu with save slots, safe-area insets, a few gameplay and crash fixes). The EA-XA speech
decoder fix (crackling dialogue) applies to every platform.

## 1. Prepare the game data (on a PC)

The phone needs the game converted by the project's importer, `hp2_import`.

1. Install the original game from your CD (a clean, unmodded retail install; total-conversion
   mods such as the "Extended" edition are not supported).
2. Build the importer (needs [Rust](https://rustup.rs); the pinned toolchain from
   `rust-toolchain.toml` is installed automatically):

   **macOS / Linux**

   ```sh
   cargo build --release -p hp2-import --bin hp2_import
   ```

   **Windows** (the libarchive bindings are not built on Windows, so leave their symbols
   unresolved; importing from an installed folder never calls them):

   ```sh
   RUSTFLAGS="-Clink-arg=/FORCE:UNRESOLVED" cargo build --release -p hp2-import --features archive --bin hp2_import
   ```

3. On Windows, copy the game folders without executables first, because the importer rejects
   an install that contains `.exe`/`.dll` files:

   ```bat
   robocopy "C:\Games\Harry Potter and the Chamber of Secrets" out\retail-src /E ^
     /XF *.dll *.exe *.bat *.cmd *.com *.drv *.lib *.ocx *.sys *.scc *.bak *.old *.orig *.tmp Thumbs.db Desktop.ini unins*
   ```

4. Import (source and output must not overlap):

   ```sh
   target/release/hp2_import --retail-root out/retail-src --output out/android-data \
     --profile retail-only --link-mode copy
   ```

   The result (about 460 MB) contains `Maps`, `Music`, `Sounds`, `System`, `Textures`, ….

## 2. Build the APK

### Requirements

- [Rust](https://rustup.rs) and the Android target: `rustup target add aarch64-linux-android`
- Android SDK with **NDK 27** (Android Studio → SDK Manager → SDK Tools → NDK), `cmake` and
  `ninja` on `PATH` (the SDK's CMake package provides both)
- JDK 17 or newer (Android Studio's bundled `jbr` works) and Gradle 8.13+ (`gradle` on `PATH`,
  or point `GRADLE_BIN` at it)
- `git` and `bash` (on Windows: Git Bash)

### One-shot build

```sh
export ANDROID_HOME="$HOME/Android/Sdk"            # Windows: $LOCALAPPDATA/Android/Sdk (default)
export JAVA_HOME="/path/to/android-studio/jbr"
bash Build/android_build.sh
```

The script:

1. fetches SDL2 and OpenAL Soft at the commits pinned in `ThirdParty/sources.json` into
   `out/android/deps` and builds them with the NDK (`arm64-v8a`, API 26, 16 KB page support);
2. builds `crates/hp2-android` (`libmain.so`) with `cargo` for `aarch64-linux-android`;
3. copies the three libraries to `Android/app/src/main/jniLibs/arm64-v8a` and runs
   `gradle assembleDebug`.

The APK is written to `Android/app/build/outputs/apk/debug/app-debug.apk`. Useful overrides:
`ANDROID_NDK_HOME` (a specific NDK), `CARGO_TARGET_DIR` (default `out/android/cargo`),
`GRADLE_BIN`.

### Faster rebuilds (Windows / Git Bash)

After one full build, `Build/android_dev_run.sh [wait_seconds] [crash_lines]` rebuilds only
`libmain.so` and the APK, installs it over adb, starts the game and prints the start of the log
and any crash log. It expects NDK 27.1.12297006 under `%LOCALAPPDATA%\Android\Sdk`, Android Studio's
`jbr` and Gradle 8.14.3 from the Gradle wrapper cache; edit the paths at the top for other setups.

### Optional: the original launcher icon

The repository ships a placeholder icon. To use the game's own icon (Hedwig) in your local build:

```sh
pip install Pillow
python Build/make_android_icon.py "<game install>/System/Game.ico"
```

The generated PNGs go to `Android/app/src/main/res/drawable-*dpi/`, which is gitignored: please
do not commit them.

## 3. Install and play

1. Install the APK: `adb install -r Android/app/build/outputs/apk/debug/app-debug.apk`
   (or copy it to the phone and open it).
2. Copy the imported data folder to the phone **as a folder named `Retail`** in the app's own
   storage, for example over USB to `Android/obb/com.hp2.game/Retail` or with adb:

   ```sh
   adb push out/android-data/. /sdcard/Android/data/com.hp2.game/files/Retail/
   ```

   Both `Android/obb/com.hp2.game/Retail` and `Android/data/com.hp2.game/files/Retail` work. Keep the data in these app folders: other
   shared-storage locations are read through Android's slow FUSE layer (start-up took 3× longer).
3. Start **Harry Potter 2**. The setup screen checks the data, asks for "All files access" and
   for a folder for saves, settings and logs (`User` and `Logs` are created inside). Then tap
   **Play**. Long-press the app icon → **Game setup** to change these later.

### Controls

- **Touch:** left half — floating movement stick; right half — drag to look; on-screen buttons
  for casting (hold and drag to aim), jumping, the map, potions, skipping cutscenes and pause.
  Menus: tap an item to select it. Broom levels get their own layout.
- **Gamepad** (tested with a USB pad): left stick move, right stick look, RT cast / interact,
  A jump, B drink Wiggenweld, X skip cutscene, Y cycle duel spell, LB/LT/RB duel spells,
  D-pad spell-lesson arrows and broom steering, Start pause, Back map. The touch overlay hides
  while the pad is in use; menus are navigable with the D-pad/stick, A and B.
- **Back button** = Escape (opens the pause menu).

### Logs and debugging

The game log is `Logs/hp2.log` in the chosen saves folder (crash logs are written next to it).
For debugging, a file `hp2.env` with `KEY=VALUE` lines in `Android/data/com.hp2.game/files/` sets
environment variables at start-up (for example `HP2_LOG=debug`), and `hp2.args` starts straight
into a map; see [Docs/ANDROID_PORT_HANDOFF.md](Docs/ANDROID_PORT_HANDOFF.md) for the full list.

## Desktop builds

The desktop (macOS/Linux) build from upstream is unchanged; see [Docs/BUILDING.md](Docs/BUILDING.md)
and the upstream repository for releases.

## License

The code is [MIT licensed](LICENSE). Third-party software credits are in [NOTICE.md](NOTICE.md);
SDL's Java glue in `Android/` is under the zlib license ([Android/SDL-LICENSE.txt](Android/SDL-LICENSE.txt)).
Original game content is not included; you must supply your own copy. This is an unofficial fan
project, not affiliated with or endorsed by the rights holders of the game.
