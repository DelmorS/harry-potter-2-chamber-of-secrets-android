# Android port: handoff notes

Written 2026-11-23 (session 1), extended 2026-11-24 (session 2, see the last section: touch controls,
viewport, data location, open bugs). Everything below is **uncommitted**
in the working tree (`git status` lists it). Read this, then `AGENTS.md` (the repository rules
still apply: report evidence, don't claim done from compilation, keep pins/goldens untouched).

## State in one paragraph

The Rust engine builds for `aarch64-linux-android`, is packaged as an APK (`com.hp2.game`), runs
on the test phone (Android 17, Adreno 750, Vulkan) and **plays**: from the
stock level-list menu, tapping *Privet Drive* loads the level and the intro cutscene (Dobby)
renders and plays with sound. Session 2 added touch controls, a window-sized viewport and external
data storage. Not done: crowds multiplying in hubs (open bug), Load/Options/save and
phone rotation untested, no CI/release.

## What was added or changed (all uncommitted)

New:
- `crates/hp2-android/` - cdylib `libmain.so`. `SDL_main` sets HOME to the app's *internal*
  files dir, forwards stdout/stderr to `hp2.log` (external files dir) and logcat, loads
  `hp2.env` (env vars) and `hp2.args` (extra argv), installs a `log` -> stderr logger
  (`HP2_LOG`), and runs `hp2_game::run_with_args` on a 256 MB-stack thread (SDLActivity's
  stack is too small for the script VM). `HP2_SELFTEST=1` checks bionic `wcsstr`.
- `crates/hp2-game/src/lib.rs` - the old `main.rs` body as `run()`/`run_with_args()`;
  `main.rs` is now a thin caller.
- `Android/` - Gradle project (AGP 8.11.1, compileSdk 34, minSdk 26, arm64-v8a only,
  `useLegacyPackaging=false`, 16 KB aligned). SDL's Java sources copied in (`SDL-LICENSE.txt`).
  `jniLibs/` is gitignored and filled by the build scripts.
- `Build/android_build.sh` - one-shot build (fetch SDL/OpenAL at pinned commits, NDK cmake,
  cargo, gradle). Run end to end on Windows/Git Bash on 2026-12-03 (`sdk.dir` is written with
  forward slashes there); the dev loop below is the faster day-to-day path.
- `Build/android_dev_run.sh` - the actual dev loop (build, install, launch, dump logs).

Android-specific fixes in shared crates (cfg'd or type-equivalent, behaviour elsewhere unchanged):
- `hp2-core` `ansi.rs`/`crc.rs`: Android arm64 `TCHAR` is `i32` (signed), like macOS.
  `core_ucc.rs`, `core_property*.rs`, `object_config.rs`, `object_instance.rs`: `wchar_t`/`c_char`
  type fixes (bionic `wchar_t` is unsigned, `c_char` is `u8`). `hp2-engine` `demo_pending.rs`,
  `level_net.rs`, `level_notify_owner.rs`: `c_char`.
- `hp2-core` `unix_path.rs` `resolve_case` (+ use in `PATH()` and `core_config.rs`
  `read_config_bytes`): case-insensitive path resolution on Android only. Needed because data
  and scripts assume case-insensitive volumes (`..\music\x.ogg`, `HpDialog.usa`).
- `hp2-wgpu` `sdl_surface.rs`: `SDL_SYSWM_ANDROID` -> `AndroidNdkWindowHandle`.
  `hp2-platform` `viewport.rs`: `SDL_WINDOW_VULKAN` instead of `OPENGL` on Android.
  `hp2-wgpu` `texture.rs`: CPU BC1 -> RGBA8 fallback (Adreno has no BC texture compression).
  `hp2-wgpu` `lib.rs`: `unlock_frame` presents surface frames even when `present=false` on
  Android (see "Findings" 2); `lock_frame` drops a stale `in_progress` frame;
  `on_uncaptured_error` and device-lost callbacks log to stderr; `HP2_WGPU_DEBUG` lines.
  `hp2-engine` `render_device_owner.rs`: `android_msaa_override` forces MSAA off on Android.
- `hp2-engine` `ui_console_views.rs` + `game_engine_owner.rs`: `android_open_main_menu`
  (auto-opens the main menu once; Findings 3). `hp2-platform` `input_pump.rs`: Android Back
  (`SDLK_AC_BACK`) acts as Escape; `HP2_EVENT_DEBUG`.
- Debug-only: `hp2-core` `debug_trace.rs` (`HP2_TRACE_MENU`, `HP2_TRACE_ALL`), `vm_string.rs`
  (`HP2_INSTR` log under `HP2_TRACE_ALL`), `hp2-engine` `script_console_owner.rs`
  (`HP2_LOCALURL` log), `hp2-wgpu` `driver_policy.rs` (`HP2_DRAW_STATS=1`). Remove or keep
  gated before committing; they are all env-gated.
- `hp2-import`: Windows build fixes (`archive.rs` `LaModeT` for non-macOS, `util.rs`
  `lexically_relative` across drive prefixes, `output.rs` `\` -> `/` in output walk).
  Built on Windows with `RUSTFLAGS=-Clink-arg=/FORCE:UNRESOLVED cargo build --release
  -p hp2-import --features archive --bin hp2_import` (libarchive symbols left unresolved:
  fine for `--retail-root` imports, archives would crash).
- `Cargo.lock` changed only by the new crate.

Suggested commit split (AGENTS.md: separate change classes): (1) Android TCHAR/c_char type
fixes, (2) `hp2-game` lib split + `hp2-android` + `Android/` + build scripts, (3) wgpu/platform
Android surface + present/MSAA fixes, (4) path case resolution, (5) auto main menu,
(6) `hp2-import` Windows fixes, (7) debug env hooks. Run the relevant CTest/cargo tests for
each domain on a supported host before claiming anything; none were run in this session.

## Environment (this PC) and how to build

- Rust via winget rustup (not on PATH in new shells: `export PATH="$HOME/.cargo/bin:$PATH"`),
  toolchain pinned by `rust-toolchain.toml` (1.99.1), `rustup target add aarch64-linux-android`.
- **Cargo cannot create `target/` in the repo** (access denied): always set
  `CARGO_TARGET_DIR="$TEMP/hp2-target"` (Android) / `"$TEMP/hp2-target-host"` (host importer).
- NDK 27.1.12297006 at `%LOCALAPPDATA%\Android\Sdk\ndk`, JBR 21 at
  `C:\Program Files\Android\Android Studio\jbr`, Gradle 8.14.3 from
  `~/.gradle/wrapper/dists/gradle-8.14.3-bin/*/gradle-8.14.3/bin/gradle.bat`.
- Native libs are built once into `out/android/build-sdl` and `out/android/build-al`
  (gitignored `out/`): SDL2 at 5d249570 and OpenAL Soft at b2c48f77 (commits from
  `ThirdParty/sources.json`), `-DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-26
  -DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON`, OpenAL with `-DALSOFT_ENABLE_MODULES=OFF`
  (NDK 27 libc++ cannot build its C++20 modules). `Build/android_build.sh` recreates them.
- Link flags used for `libmain.so`: `CARGO_ENCODED_RUSTFLAGS` with `-L native=<sdl dir>`,
  `-L native=<al dir>`, `-lSDL2`, `-lopenal`, `-Clink-arg=-Wl,-z,max-page-size=16384`, linker
  `aarch64-linux-android26-clang.cmd`. See `Build/android_dev_run.sh`.
- The game install must be a clean retail copy: the "HP2 PC Extended" mod install was not
  importable.

### Game data
Clean retail data is imported with the Windows-built `hp2_import`. It needs a staged copy
without `.dll/.exe/...`; the staging used `robocopy` of System, Maps, Textures, Sounds, Music,
Help into `out/retail-src` with `/XF *.dll *.exe *.bat *.cmd *.com *.drv *.lib *.ocx *.sys *.scc
*.bak *.old *.orig *.tmp Thumbs.db Desktop.ini unins*`. The clean install passes the strict
42-map / 141-Ogg gates unmodified.
`hp2_import --retail-root <staged> --output <out/android-data> --profile retail-only
--link-mode copy` (paths must be Windows-style, source and output must not overlap).
Push to the phone (since session 2 the data lives in the app's external dir, `adb push` works there):
`adb push out/android-data/. /sdcard/Android/data/com.hp2.game/files/harry-potter-2/Data/Retail/`.
(Already done on the phone; ~460 MB, 539 files. Redo after `adb uninstall`; `adb install -r` keeps it.)
The old internal location (`files/.local/share/harry-potter-2/...` via `run-as`) still holds an old
copy; `HP2_INTERNAL_DATA=1` in `hp2.env` switches back to it (useful because `adb shell` cannot read
the app-created subfolders of the external dir, while `run-as` can read the internal one).

### Phone and adb
Wireless debugging: `adb mdns services` shows `_adb-tls-connect._tcp <ip>:<port>`; then
`adb connect <ip>:<port>` (port changes between sessions). Vendor firmware blocks `logcat`.
Use `export MSYS_NO_PATHCONV=1` in Git Bash for `/sdcard/...` paths. Game stdout is in
`/sdcard/Android/data/com.hp2.game/files/hp2.log`; the engine log (UTF-16) and crash logs
are inside the app: `adb exec-out run-as com.hp2.game cat
files/.local/share/harry-potter-2/User/HarryPotter2.log`, crashes in `.../Logs/`.
`adb screencap` returns the *unrotated* 1280x2800 buffer in some states; the window itself is
landscape 2800x1280. Use `adb exec-out` (not `adb shell`) when cat-ing binary files.

## Debug switches (files in `/sdcard/Android/data/com.hp2.game/files/`)

- `hp2.env`: one `KEY=VALUE` per line, applied at startup. Useful: `HP2_LOG=info|debug`,
  `WGPU_BACKEND=vulkan` (wgpu otherwise picked GLES/EGL once), `SDL_ACCELEROMETER_AS_JOYSTICK=0`,
  `HP2_CAPTURE_FRAMES=/data/data/com.hp2.game/files/cap` + `HP2_CAPTURE_FRAME_INDICES=300,900`
  (800x600 PNGs of what the engine rendered; pull with `exec-out run-as ... cat`),
  `HP2_WGPU_DEBUG=1`, `HP2_DRAW_STATS=1`, `HP2_EVENT_DEBUG=1`, `HP2_TRACE_STATES=1`,
  `HP2_TRACE_MENU=1`, `HP2_TRACE_ALL=1` (every script call), `HP2_SELFTEST=1`,
  `HP2_NO_AUTOMENU=1` (see below).
- `hp2.args`: first line `hp2_game`, then e.g. `Entryhall_hub.unr` or `PrivetDr.unr` to
  start straight in a map. Use together with `HP2_NO_AUTOMENU=1`. Delete the file for a normal start.
- To test graphics settings edit `User/HP.ini` section `[WgpuDrv.WgpuRenderDevice]` (pull,
  edit locally, push to `/data/local/tmp`, `run-as ... cp`); `rm` it to regenerate.

## Findings worth remembering

1. **Black world = 4x MSAA.** `UseAA=True`/`NumAASamples=4` (written into `HP.ini` from the
   importer template) makes the 3D world black on Adreno 750 while UI/menus draw. Mipmaps, fog,
   alpha-to-coverage are fine. Worked around by `android_msaa_override`. Root cause (resolve/
   store ops on a tiler?) is unknown; worth a look if anti-aliasing is wanted on mobile.
2. **Frozen picture after a level change** (`Lock outcome code 3` forever = wgpu
   `CurrentSurfaceTexture::Timeout`): frames closed with `Unlock(present=false)` drop an acquired
   swapchain image that wgpu-Vulkan on Android never gets back. Fixed by presenting them.
3. **No main menu at start.** The shipped `HGame.u` opens `FEBook` page Main from `FEBook.Created`
   and `HPConsole` then calls `CloseBook` unconditionally in the same tick (the prototype `.uc`
   source in `HarryPotter2/Unreal` does not match the retail package; don't trust it for
   behaviour). The "main menu" of this game version is the stock level list (Privet Drive,
   Whomping Willow, ..., Exit). `android_open_main_menu` calls `FEBook.OpenBook("Main")` and
   `OnLevelLoadDone` once after ~120 frames, **from the engine tick**: doing it from the
   render hook (between Lock and Unlock) stalled presentation.
4. Esc/Back in a level opens the in-game folio; its X button + Yes quits the app.
5. (Fixed in session 2) Touch used to need two taps in menus; `MenuTap` now hovers then clicks.
   `adb shell input swipe X Y X Y 100` at the item is a reliable test tap. The Privet Drive item
   is at about (1971, 643) with the window-sized viewport.
6. (Fixed in session 2) The viewport is now the window size; the console UI is a centred 4:3
   region inside it (`ui_width = min(clip_x, 640*scale)` in `game_tick/draw.rs`).
7. `FEBook` scripts print `EyeBlink anim doesn't exist`, `CutError` lines in the intro; those
   come from the scripts/data and were not investigated (they may be normal).
8. Android 16 KB pages: libs must be linked with `max-page-size=16384` and stored uncompressed.
9. Never use `HP2_STOCK_MENUS`/`HP2_STOCK_HUD` unless comparing; the Rust UI mirrors the stock
   pages (see `Docs/UI_REWRITE.md`).

## Suggested next steps (in order)

1. **Controls (done in session 2, needs polish).** Remaining: test with a Bluetooth gamepad (the
   stock `JoyX/JoyY` bindings are ~150x weaker than W/A/S/D and `JoyX` turns instead of strafing,
   so analog pad movement is probably weak too: consider remapping in `game_controller.rs`),
   analog walk speed for the touch stick (it is digital WASD now), duel spell buttons (1/2/3),
   a settings toggle/opacity/size for the overlay, left-handed layout, a test of the 180-degree
   landscape flip and of broom/Quidditch levels (controls were only checked in `Ch2Skurge`).
2. **Audio crackle.** Fixed in session 5: the EA-XA decoder read nibbles in the wrong order.
3. **Resolution/aspect.** The viewport now follows the window; still to check: menu/UI scale on
   the wide canvas, rotation, performance at 2659x1061 (the render scale option can lower it).
4. **Performance and quality**: measure fps (`HP2_FRAME_TIMING=1`), try the MSAA root cause,
   shadows/fog cost on Adreno.
5. **Menus**: verify Options, Load/Save (save forks a CoW child via `fork()`; consider
   `HP2_SYNC_SAVE=1` on Android), Credits; text rendering shows no native text backend.
6. **Housekeeping**: run `Build/android_build.sh` clean, remove or keep gated debug hooks, split
   into commits (above), add Android notes to `Docs/BUILDING.md`, decide release signing (APK is
   debug-signed), consider a CI job. Keep `ThirdParty/sources.json` pins untouched.

## Re-verify quickly

`bash Build/android_dev_run.sh 25 5` (phone connected, env/args files as above). Expect: process
alive, `HP2_AUTOMENU opened main menu` in `hp2.log`, the level list on screen; tap Privet Drive
twice (`adb shell input tap 2398 643; sleep 1; adb shell input swipe 2398 643 2398 643 200`),
wait ~30 s, then the Dobby cutscene.

## Session 2 (2026-11-24): touch controls, viewport, data location

Uncommitted, on top of everything above.

- **Touch controls** `crates/hp2-platform/src/touch_controls.rs` (pure policy + unit tests) wired
  into `input_pump.rs` (`SDL_FINGER*` events, `touch_mouse` flag on synthesized mouse events).
  Active on Android (`HP2_TOUCH_CONTROLS=0` disables, `=1` enables elsewhere). Floating move stick
  (left 42% of the screen, drives the W/A/S/D keys: the stock `JoyX/JoyY` bindings are `Speed=2`/`1` vs 300 on the keyboard aliases, so analog barely moved Harry), drag-to-look anywhere else (`MouseX/Y`, `HP2_TOUCH_LOOK`
  gain, default 0.35), buttons: CAST (LeftMouse), JUMP (Ctrl), SPELL (Space), POTION (Q), MAP
  (Tab), SKIP (Enter), pause (Escape). Only in gameplay (`game_controller::menu_mode()` false).
  Menus keep SDL touch-to-mouse; `MenuTap` delays the click 2 pump frames after the hover so one tap
  works (verified: one tap on Privet Drive loads the level).
- **Overlay drawing**: `ui_hud::paint_touch_controls` (round buttons + pixel icons from filled rows),
  called from `game_draw_owner::console_event_post_render` with org/clip reset to the full
  viewport (the console draws in a centred 4:3 region, which is why a first attempt was misplaced).
- **Viewport follows the window on Android**: `platform_owner.rs` forces `UseDesktopResolution`,
  `resize` no longer skips fullscreen and rebuilds the fullscreen scene targets
  (`prepare/commit_fullscreen_targets`); the pump issues `ResizeViewport` when the window size
  differs from the viewport. Canvas is now 2659x1061 = window. Rotation (sensorLandscape flip)
  goes through the same path but was NOT tested by physically rotating the phone.
- **Data location**: `hp2-android` sets `XDG_DATA_HOME` to the external files dir, so data, saves,
  settings and logs are in `/sdcard/Android/data/com.hp2.game/files/harry-potter-2/` (Data/Retail,
  User, Logs). `HP2_INTERNAL_DATA=1` in `hp2.env` restores the old internal location (needed for
  `adb run-as` log reading: adb shell cannot read the app-created subfolders). Existing data was
  migrated with `adb exec-out run-as ... tar c | tar x` then `adb push`.
- **Open: crowds multiply in hubs.** Starting `Entryhall_hub.unr` directly logs
  `CutSceneLog:<LevelStart_EntryHallHub_GStateNN> starting for the 1 time` for *every* GState
  variant (03, 050, 035 ... 180) plus `CutError` lines and `CreatureGenerator: couldn't spawn`.
  Looks like the game-state selection of the level-start cutscene does not gate (all variants
  run). Not diagnosed; check whether it also happens on desktop and after a normal story start.
- (The `HP2_TOUCH overlay` debug eprintln in `ui_hud.rs` was removed in session 9.)

### Session 2 details worth knowing

- **Test levels**: every hub (`Entryhall_hub`, `Grounds_hub`, ...) starts with a non-skippable
  cutscene where the player cannot move, so it is useless for testing controls. `Ch2Skurge.unr` is
  controllable right away (`hp2.args`: `hp2_game` then `Ch2Skurge.unr`, plus `HP2_NO_AUTOMENU=1` in
  `hp2.env`). Remove both again for a normal start.
- **Drive the touch UI from the PC**: `adb shell input swipe x1 y1 x2 y2 ms` injects a finger
  (coordinates in the 2800x1280 landscape space; the 2659x1061 window starts about 142 px from the
  left). Hold the stick up: `swipe 600 900 600 600 3000`. Buttons are in `touch_controls.rs`
  (`BUTTONS`, offsets from the right/bottom edge in screen-height units).
- **Debug env**: `HP2_TOUCH_CONTROLS=0|1`, `HP2_TOUCH_LOOK=<gain>` (default 0.35).
- **Platform facts discovered**: the Android window is 2659x1061 (insets), not the 2800x1280 panel;
  SDL touch coordinates are normalized to that window; the console canvas the HUD draws on is a
  centred 4:3 region, so overlays must reset `Org/Clip/Size` to the full frame (done in
  `game_draw_owner::console_event_post_render`).
- **Stick = WASD**: stock `JoyY` is `aBaseY Speed=2`, `JoyX` is `aBaseX Speed=1` (turns), while the
  keyboard aliases use `Speed=+-300`. Analog axes therefore barely moved Harry (and with an inverted
  sign), so the touch stick presses W/A/S/D with hysteresis.
- **Open bug, crowds in hubs** (user report: many characters keep appearing in the Potions-class
  hub, as if spawned endlessly). Evidence so far: starting `Entryhall_hub.unr` logs
  `CutSceneLog:<LevelStart_EntryHallHub_GStateNN> starting for the 1 time` for *every* variant in a
  row (03, 050, 035, ... 180, plus `04020GoToPotions`, `07080Parselmouth`, ...), with `CutError`
  (`Trying to issue command to BaseCam1 when actor is captured by CutScriptDisk1`) and
  `CreatureGenerator: couldn't spawn the baseCreature:HGame.GFemSly2` etc. The game-state selection
  of the level-start cutscene seems not to gate. Unknown yet: whether this is Android-only (c_char
  is unsigned on aarch64 Android, wchar_t unsigned: a signedness bug in VM comparisons would show
  here), caused by launching a map directly (no game state or save), or reproducible on desktop.
  Next: run the same map on Linux arm64/macOS, then find in the VM (`HP2_TRACE_ALL=1`,
  `HP2_TRACE_STATES=1`) which condition lets all GState variants run; also reproduce through the
  normal story path (menu -> Privet Drive ...).
- Not touched in session 2: audio crackle, MSAA root cause, Options/Load/Save, release signing, CI,
  rotation test, a real-finger test of the controls (all checks used adb-injected touches).

## Session 3 (2026-11-24): start menu, save slots, landscape, travel crash

Uncommitted, on top of the above.
- **Start menu** (`hp2-engine` `start_menu.rs` drawing/tick, `start_menu_model.rs` pure state machine + tests,
  `hp2-platform` `overlay_input.rs` input capture): New Game / Continue / Quit and a 3-slot picker, drawn over
  `Startup.unr`. On by default on Android; `HP2_START_MENU=1` elsewhere, `=0` brings back the stock level list.
- **Slots** (`save_slots.rs`): slot n = directory `User/Save/Slot<n>`; picking one points `System.SaveSlotPath`
  there, so `SaveGame(0)` (book `SavePoint`, cutscene saves), `LoadGame 0` and the persistent-actor cache all
  follow, isolated per slot. `slot.meta` (map + time) is written at save time for the menu. New Game wipes the slot.
  Verified on the phone: new game in slot 1 -> save landed in `Slot1` (`HP2_SAVE slot dir=...` in hp2.log) ->
  restart -> Continue shows "Whomping Willow" -> loads it. Book pickup itself still to be triggered by hand.
- **Landscape always**: manifest `landscape` + `SDL_IOS_ORIENTATIONS` hint (SDL otherwise asks for FULL_USER).
- **Fixed crash (skip intro cutscene 3x, SIGABRT)**: `game_tick_owner::server_switch_travel` cleared
  `info.next_url` after `Browse`, when the old level (and that LevelInfo) was already collected -> `realloc` on a
  freed FString. NextURL is now cleared before the browse, from a copy.
- **Open crash (flaky, seen once)**: SIGSEGV in `level_lifecycle_owner::clear_deleted_actor_reference`
  (`CleanupDestroyed`, called from level tick) in Adv1Willow after several skips: dereferences a dangling actor
  reference. Not diagnosed. Symbolicate with the maps trick: `run-as ... cat /proc/<pid>/maps` shows libmain inside
  `base.apk`; text vaddr = frame - mapstart + 0x307000 (`llvm-addr2line` on the unstripped libmain).
- **Touch control fixes**: (1) the pump read SDL's relative mouse state, which on Android carries every finger
  as mouse motion, so the stick also turned the camera (and probably caused the "inertia" through the engine's
  mouse smoothing): `input_pump.rs` now zeroes that delta whenever `touch_controls::enabled()` (a real USB/BT
  mouse on a phone is therefore ignored for looking). (2) A finger held on a button now also looks once it moves
  more than `DRAG_SLOP`, key stays held (`touch_controls.rs`, unit test added). Checked with adb-injected swipes:
  strafing no longer turns the camera, dragging from CAST turns it.
- **"Sticking" hardening (user report: inertia + wrong look sensitivity after a while)**: not reproduced as such.
  Two causes fixed: (1) touch looks are now summed and sent as the mouse axis every pump frame, zero included
  (`flush_touch_look`): axis values persist in the engine until the next axis event, so an ungrabbed mouse (the
  UWindow cursor was visible in one capture) left the last look value turning the camera; (2) `touch_controls::
  reconcile` releases fingers SDL no longer reports (cancelled touch from an edge gesture / notification shade
  never sends FINGERUP, leaving the stick and W held). Open: the stock camera also drifts back behind Harry
  for a few seconds after a look drag (looked like inertia in screenshots); the sensitivity complaint is unexplained.
- **ROOT CAUSE of "inertia" and of the missing/stuck cutscene bars after Continue**: `game_load_map_owner.rs`
  `SyncTime` wrote `ULevel::TimeSeconds` as an `f64`, while the level tick, the package serializer and
  `hp2_core::time` treat `FTime` as 32.32 fixed point (`i64`). A loaded level therefore had
  `LevelInfo.TimeSeconds ~ 1.07e9`, where `f32 + 0.03` does not change: all script time stood still (HUD slide
  hook measured `dt = 0` so the letterbox stayed 5 px high / never slid out; camera smoothing and
  `MouseZeroTime` logic ran off a frozen clock -> seconds of camera drift after a look drag, 16-23 mean frame diff
  before vs ~0.3 after). Fixed to write `time::from_float(info.time_seconds)` (`ClearTime` writes i64 0).
  Affects every platform that loads saves, not just Android. `HP2_HUD_TRACE=1` (ui_hud.rs) logs the letterbox state.
- **Look sensitivity check** (`HP2_INPUT_TRACE=1`, `start_menu::trace_input` + `input_pump::flush_touch_look`): the
  Controls-page slider reaches the live player (`MouseSensitivity=7.525` before and after Continue). A touch drag
  of 8.7 axis units/frame gave `SmoothMouseX ~ -2200`, i.e. the setting multiplies as in the stock game. The
  frozen-`TimeSeconds` bug above also disturbed the stock mouse smoothing, so earlier "setting has no effect"
  observations after Continue are probably (not proven) that bug. Touch gain itself is the fixed `HP2_TOUCH_LOOK`
  (0.35) times the "More options" X/Y multipliers (default 1.0, `sens=(1, 1)` in the trace).
- **Red tint on coloured-light levels (Whomping Willow)**: lightmaps/fogmaps (`TEXF_RGBA7`) had red and blue
  exchanged on Android (Willow's blue night rendered red; Entry/Ch2Skurge, whose light is near neutral, looked
  right, and the committed `render-baseline` goldens are neutral, so nothing caught it). Found by swapping R/B
  of a screenshot (walls/floor matched the user's PC capture, sky/actors did not) and then of the upload.
  `render_device_owner.rs` now exchanges them on Android (`HP2_LIGHTMAP_RB=0|1` overrides). NOT understood why
  Android differs from the other targets (same Rust code), and desktop was not checked: compare a coloured-light
  level (Adv1Willow) on macOS/Linux; if desktop is also red, the exchange belongs on every platform. BC1/DXT
  decoding was ruled out (Adreno 7xx exposes BC natively; the CPU fallback is not used there).
- **Touch look gain** raised from 0.35 to 1.0 (`HP2_TOUCH_LOOK` overrides), at the user's request.
- **Vertical look while walking**: stock script, not a touch bug. `Harry.uc` (~line 4677) calls
  `cam.SetPitch(-1500)` every frame while `bHarryMovingNotAiming && bAutoCenterCamera`; `bAutoCenterCamera`
  is the Controls-page "auto center camera" option (default true). Untick it (or set `bAutoCenterCamera=False`
  in `HGame.Harry` of User.ini) to look up/down while walking. Not changed in code.
- **Open: crash while entering Adv1Willow after the Privet Drive -> FlyingFord cutscene chain**
  (skipping cutscenes; reproduced with correct SKIP taps, timing-dependent, not skip-count dependent, not
  `HP2_SYNC_SAVE`, not Android heap pointer tagging). Three different sites in different runs, all right after
  `Adv1Willow` actors are created/destroyed: `clear_deleted_actor_reference` (dangling actor ref, now guarded by
  `contains_object` in `level_lifecycle_owner.rs`), object-hash chain walk in `lookup_object_with` (garbage
  `hash_next` such as 0x6d_0000_0000), and a null deref inside the Adreno Vulkan driver in
  `wgpu_hal::vulkan::Device::destroy_buffer` (dropping a staging buffer). Looks like memory corruption or
  exhaustion (device had 11.1 of 11.3 GB used) rather than one logic bug. `HP2_UNHASH` (core_access.rs
  `free_slot`) prints when an object is not in its expected hash chain at free; it did not fire. Next: reproduce
  with GWP-ASan (`android:gwpAsanMode="always"`) / on desktop, check `upload_rgba8` staging usage during level load.
  Symbolicate frames with `llvm-addr2line` after finding libmain's text base (see earlier note).
- Window insets flip between the two landscape orientations: the 2659x1061 window starts at x=0 or x~142 of the
  2800x1280 panel, so adb tap coordinates for overlay buttons move by ~142 px (SKIP ~ (2362|2500, 440)).

## Session 4 (2026-11-24): new-game skip crash fixed

- **ROOT CAUSE of the Adv1Willow crash** (new game, skip ~4 cutscenes -> SIGSEGV; the "three different
  sites" above): `EngineState::cleanup_slots` (per-class reference offsets used by
  `level_lifecycle_owner::cleanup_destroyed_direct`, added in 3f36348) is keyed by the class *address* and was
  never invalidated. Travel garbage-collects the previous map's classes and the allocator hands that memory to
  other classes, so the cache returned another class's offsets: the cleanup read garbage pointers (and could clear
  "references" inside unrelated memory, which explains the corrupt hash chains). A temporary diagnostic logged
  `HP2_STALE_SLOTS class 0xb400006d8520b7e0 was (22853, ..) now (23194, ..)` twice per new-game run. Platform-
  independent bug; Android's allocator just reuses addresses sooner.
- Fix: `CoreAccess::object_free_epoch()` (hp2-core `core_access.rs`, bumped in `free_slot`); `cleanup_slots`
  (engine) and `property_slots` (core, same keying) are cleared when the epoch moved. `native_class_cache` is left
  as is (native classes live until pre-exit). Verified on the phone: two new games with 20 skips each, no crash
  (before: crash at the 4th-5th skip every time).
- Crash reporter now records `fault_pc`, `image_base` and `image_path` on Android too (`crash_reporter.rs`), so
  frames symbolicate directly: `llvm-addr2line -f -C -i -e <unstripped libmain.so> <frame - image_base - 4>`.
  Keep the unstripped `$TEMP/hp2-target/aarch64-linux-android/release/libmain.so` of the installed build.
- Not run: host unit tests (Windows host cannot build hp2-core: unix-only `hp2-bootstrap-paths`); run the
  hp2-core/hp2-engine suites and the retail map sweep on Linux/macOS before committing.
- **Fixed: animation channels lost after loading a save** (Whomping Willow roots froze after Continue while their
  dust/sounds still fired). Persistent serialization skips `AActor.AuxAnims` (`property_archive.rs`, mirrors the
  retail archive), so a loaded owner had `AuxAnims` empty although its `AnimChannel` actors (Owner, Mesh, AnimBone,
  anim state) were restored and kept ticking; the skeleton only blends channels listed in the owner's `AuxAnims`.
  `actor_anim_owner::relink_loaded_channels` re-appends every `AnimChannel` to its owner (level actor order = spawn
  order; transient `SkelAnim` copied from the owner) in the saved-level branch of BeginPlay (`SyncTime` op in
  `game_load_map_owner.rs`). Checked with a temporary trace: after Continue both willows had `aux=0`, now `aux=3`.
  Not checked: the travel persistent-actor cache (`load_persistent_actor_cache`) path, and whether insert-vs-append
  order matters for channels on overlapping bones (the willow's are disjoint).
- **Launcher icon**: Hedwig from the retail `System/Game.ico` (64x64 is the largest in both the .ico and
  `Game.exe`), built by `Build/make_android_icon.py <Game.ico>` into an adaptive icon (`mipmap-anydpi-v26`,
  owl foreground at 76 of 108 dp over a blurred copy) plus legacy PNGs. Rerun the script to regenerate.
- **Touch controls in cutscenes**: only SKIP and pause are drawn and react; the stick, looking and other buttons are
  off and anything held is released on entry (`touch_controls::request_cutscene`/`sync_cutscene`, unit test
  `cutscene_keeps_only_skip_and_pause`). The engine reports it from `ui_hud::paint_touch_controls`:
  `Harry.bIsCaptured || myHUD.bCutSceneMode`. Verified on the phone in the Privet Drive intro and back in gameplay.
- **Button layout v2** (user request): SKIP moved to the top edge left of pause; CAST up/in from the corner
  (from_right 0.30, from_bottom 0.34), JUMP/SPELL shifted with it, POTION/MAP above. adb SKIP tap is now about
  (2482, 225) with the window at x~142 (was (2500, 440)).
- **Open: crash while saving at the next save point after Adv1Willow** (user report, crash-20261124-163139): the forked
  background save died with SIGSEGV (`status 11`), the foreground retry crashed in `core_save::object_is_in` from
  `tag_export` recursion: an object property points at a freed object (flags readable, Outer chain garbage, fault
  0x800000031). `SaveMapping::visit_object` now detects references to objects not in the object table, logs
  `HP2_SAVE_DANGLING <ptr> held by <object> at +<offset> <property>; cleared` to hp2.log and nulls the slot (what GC
  cleanup would have done). This is a guard plus diagnostic; the code that leaves the dangling reference is not
  found yet; the log line names the holder and property.

## Session 4b (2026-11-24): audio crackle, frame rate

- Audio crackle experiments (48 kHz context, `alsoft.conf` with larger periods) were reverted in session 5;
  the cause was the EA-XA decoder, see session 5.
- **60 Hz cap**: the system ran the game window at 60 Hz on the 120 Hz panel (FIFO vsync -> max 60 fps).
  `HP2Activity` now asks for the highest refresh mode (`preferredDisplayModeId`); `dumpsys display` shows 120 Hz.
- **Measuring**: `HP2_FRAME_TIMING=1` now also prints a `HP2_FRAME` line every 300 ticks (tick/interval
  p50/p95/max, average world tick, render, swapchain acquire, submit+present). `simpleperf` cannot sample here
  (vendor kernel refuses perf events to apps), so `hp2-android` has a built-in sampler: `HP2_PROFILE=<s>` (+
  `HP2_PROFILE_DELAY`, default 45 s) writes `hp2_profile.txt` (frame-pointer stacks + libmain base); the analysis
  script used was a small Python wrapper around `llvm-addr2line -f -C -i` (not committed).
- **Fixed hot spots** (Adv1Willow, game thread): touch overlay drew ~700 canvas tiles a frame (9.5%) -> one tile per
  control from a generated atlas texture (`ui_hud::touch_atlas`, imported through `from_bmp`, per-row fallback
  kept); UI property-by-name lookups (`stock_graphics_menu::find_property`) and object-by-path lookups
  (`ui_host::find_named`, used by `find_class`/`find_texture`/HUD `find_function`/resolution modules) are memoized
  per `object_free_epoch` (~12% before); re-uploading a resident texture (dynamic lightmaps, procedural textures)
  no longer splits the frame with a submit unless queued/encoded draws use that texture
  (`RenderLoop::flush_before_rewrite`, `encoded_textures`).
- Result: Willow p50 tick 13-25 ms -> 8.5-16 ms (view-dependent; world tick ~2.5 ms, rest render).
- **Remaining hot spots** (share of game thread): wgpu batch encode/submit (`unlock_frame`) ~24%, world draw ~20%,
  level tick ~12%, occlusion ~10%, `stock_resolution_popup::install` ~3% per frame, `cleanup_destroyed_direct` ~4%,
  `audio_core_host::stream::create_stream` ~2% (torches retry a streaming sound every frame after "More than 32
  streams in use"). ~28% of samples are outside libmain (driver/libc).

## Session 4c (2026-11-24): audio output experiments (reverted)

- An OpenAL `wave`-backend capture (`drivers=wave` via `ALSOFT_CONF` in `hp2.env`) was useful: it records the exact
  mix, which proved the crackle was already in it. AAudio through OpenAL's SDL2 backend did not help and was
  reverted (OpenSL ES only again). Per-thread CPU: `alsoft-mixer` ~4%, `hp2-file-stream` ~14%, game thread one core.

## Session 5 (2026-11-25): speech crackle ROOT CAUSE = EA-XA nibble order (all platforms)

- AAudio (session 4c) did not help, and the user heard the same crackle in the `wave`-backend capture, so the
  defect is in the mix, not the Android output path. Loud lines (Dobby, `pc_dob_privetintro_63`) crackle most.
- `hp2-codecs` `eaxa.rs` decoded the **low** nibble first; EA-XA (vgmstream `decode_ea_xa_v2`) stores the **high**
  nibble first. Swapped residual pairs make loud lines overflow and clamp: over 150 retail AllDialog lines, 2068
  clipped samples with the old order, 0 with the fixed one (fixed-order peaks sit just under 32767, i.e. the
  encoder normalised them). Only predictors 0-3 occur, as in EA's 4-entry XA table. Fixed + `high_nibble_decodes_first`
  test. This bug was shared by Windows/macOS/Linux builds, not Android-specific.
- Confirmed by ear on the phone. Analysis used a small Python UE-package parser and decoder (not committed).
- Not handled (no retail occurrence seen): v2 PCM frames (header byte `0xEE`).
- Cleanup: reverted the 48 kHz context, generated `alsoft.conf` (`HP2_AL_PERIOD(S)`) and OpenAL SDL2 backend;
  removed the test lines from the phone's `hp2.env` and the capture/profile files.

## Current state and upstream merge notes (2026-11-25)

**Git.** Local branch `android-port`, two commits on top of `main` `74aa4c3`, working tree clean, not pushed:
- `53609e1` Fix EA-XA decoder nibble order (dialogue crackle): `hp2-codecs/src/eaxa.rs` + test; all platforms.
- `97860bf` Android arm64 port (experimental): everything else (101 files, ~9.7k lines), incl. this document.

**Phone state.** `hp2.env` = `HP2_LOG=info`, `SDL_ACCELEROMETER_AS_JOYSTICK=0`, `WGPU_BACKEND=vulkan`. Audio is
OpenAL Soft OpenSL ES with default buffers (44.1 kHz). Not re-checked by ear after the buffer revert; if clicks
return, tune `period_size`/`periods` separately. The duplicate internal data copy was deleted; internal
`files/.local/share/harry-potter-2/User` (old `Slot1`) kept. `HP2_INTERNAL_DATA=1` now needs the data copied in again.

**CMake presets (`CMakePresets.json`).** Named configure/build/test configurations for macOS arm64, Linux arm64 and
Linux x64 (Release, `asan-ubsan`, `tsan`, `full-smoke`, `retail`). CMake drives the product: Corrosion builds the Rust
crates, pinned SDL2/OpenAL/libarchive, CTest labels (`data-none`, retail), install/bundle. Upstream CI runs
`--preset macos-arm64` and `linux-x64`. There is no Windows preset (`hp2-bootstrap-paths`/`hp2-launcher` do not compile
on Windows). An Android preset is not needed: presets mean "build on this host and run CTest here", while Android is
an NDK cross-build plus a Gradle APK whose tests can only run on a device; `Build/android_build.sh` covers it.

**Upstream CI impact.** `hp2-android` is entirely `#![cfg(target_os = "android")]` and enables the same engine features
as `hp2-game`, so `cargo test --workspace` / `clippy -D warnings` on Linux/macOS see nothing new. Android-only code
elsewhere is behind `cfg(target_os = "android")` (34 sites). Shared engine code did change; run the fork's CI before
opening a PR (Windows cannot reproduce it).

**Open ideas for merging into upstream `main` (not done):**
1. CI guard instead of a preset: `cargo clippy --target aarch64-linux-android -p hp2-android` (GitHub runners ship the NDK).
2. Docs: `Docs/ARCHITECTURE.md` still says 18 workspace packages (now 19, add `hp2-android`), the `AGENTS.md`
   ownership table, an Android section in `Docs/BUILDING.md`.
3. Split into PRs: (a) the EA-XA fix; (b) desktop-relevant fixes (save dangling-reference guard,
   `object_free_epoch` cache invalidation, UI lookup memoization, texture re-upload flush); (c) the Android port.
4. Call out workarounds in the PR text: MSAA forced off on Android (root cause unknown), automatic main-menu open,
   unconditional surface present on Android.

## Session 6 (2026-11-25): context-dependent touch layout, duel selector scale

- `touch_controls::Scene` (cutscene / lesson / duel), reported by `ui_hud::touch_scene` and applied by
  `sync_scene` in the pump (replaces `request_cutscene`/`sync_cutscene`). Lesson = `Harry.CurrSpellLesson`
  live: only pause + four arrow buttons (UP/DOWN/LEFT/RIGHT -> arrow keys -> stock `bSpellLesson*`), no stick
  or look. Duel = `HPHud.managerSpellSelector` live: SPELL (Space = `bDuelCycleSpell`) shown, JUMP hidden.
  SKIP only in cutscenes. Atlas widened to 16 cells (arrow icons). Unit tests in `touch_controls.rs`.
- `ui_spell_selector.rs`: scale = min(width/640, height/480) (retail: width only), so the three duel icons fit
  on wide canvases; identical to retail on 4:3. Verified in `Duel01.unr` on the phone. The spell lesson layout
  was NOT seen on the phone (lessons live in Grandstaircase_hub / Grounds_hub, need the story state).
- Touch button art redrawn: `ui_hud::touch_atlas` now renders vector glyphs from signed distance functions
  (capsule/box/polygon/star, analytic antialiasing) on 256-texel cells (2048x1024 atlas, cell `2*label+pressed`,
  knob after them) with a gradient fill, top highlight, rim and glyph glow. Additive style: black = transparent.
  The atlas BMP can be pulled with `adb exec-out run-as com.hp2.game cat files/hp2_touch_atlas.bmp` (R/B stored
  swapped). The pixel-row `touch_icon` art remains only for the no-atlas fallback.
- Layout v3 (user request): CAST (r 0.10, same as JUMP) moved up/left to from_right 0.45, from_bottom 0.75 (near the top, left of MAP);
  the old CAST corner is plain look area. SPELL (duel only) moved to (0.76, 0.45). Test
  `buttons_shown_together_do_not_overlap` checks every scene's layout.
- Double tap + hold in the look area (right of `STICK_ZONE`, off buttons) holds CAST (left mouse) and keeps
  aiming with the same finger (`Role::Look { casting }`). Tap <= 0.25 s and <= 0.04 travel, second touch within
  0.30 s and 0.18 height units. Shares one press with the CAST button (`cast_held`). Unit-tested only; not yet
  confirmed on the phone by a real finger.

## Background / resume (fixed 2026-11-25)

- **Black screen after returning to the app**: Android destroys the `ANativeWindow` when the app is
  backgrounded and SDL hands out a new one on resume; the WGPU surface stayed on the old window and
  every frame failed with `ERROR_SURFACE_LOST_KHR`. Fix: `render_device_owner::ensure_android_surface`
  (runs before each Lock on Android) compares `SdlWindowHandles::window_key()` with the window the
  surface was built on, and also reacts to a `Lost`/`NoDefaultConfig`/`NoSurface` frame; it rebuilds the
  surface via `hp2_wgpu::replace_surface` on the same instance/device, so the game state, textures and
  pipelines survive. Log line: `WgpuDrv: surface recreated for native window 0x...`.
- System bars came back after resume: `HP2Activity` re-applies immersive fullscreen in
  `onWindowFocusChanged`.
- **Interface margin** ("UI margin" on the More options panel, `[SDLDrv.SDLClient] UiMargin`, 0..10 %
  of the screen height, default 2 on Android, 0 elsewhere): since the app is immersive fullscreen the
  rounded display corners cut HUD corners. Live value in `hp2_platform::safe_area`. Applied to the
  gameplay HUD by insetting the Canvas (Org/Clip/Size) around HUD `PostRender`
  (`game_draw_owner::actor_event_post_render`; not in menus or cutscenes), to the touch buttons and
  stick home (`touch_controls::State::centre`) and to the FPS counter (`game_tick/draw.rs`).
- **HUD margin, second approach**: HUD scripts set their own canvas origin, so insetting the Canvas missed the
  top-left health bolt. Now `render_device_owner::with_ui_inset` scales every DrawTile issued during HUD
  `PostRender` uniformly towards the screen centre (tiles spanning the full width/height are overlays and stay).
  Log line `HUD: interface margin N% active`.
- **No location music after loading a save** (all platforms): level music only starts from
  `NewMusicTrigger`/`MusicTrigger`, whose `Triggered` flag is transient, so a loaded save is silent until the next
  trigger (within a session the old music just kept playing). `music_resume.rs`: every successful `PlayMusic` is
  written to `slot.music` in the player slot; `LoadGame` arms a restore; ~1.5 s after the new level is in, if no
  script started music and no music voice plays, the remembered song starts with a 2 s fade (`HP2_MUSIC` in
  hp2.log). Slots saved before this change have no `slot.music` until music plays once.

## Session 6b (2026-11-25): frame time, round 2

Measured in `Adv1Willow` (`hp2.args`, `HP2_FRAME_TIMING=1`, `HP2_PROFILE=20`): CPU bound on the game thread
(acquire ~0.1 ms, render 6-15 ms). Fixed (share of game-thread samples before -> after):
- `hp2_wgpu::configure_surface` queried surface capabilities every Lock (5.0% -> 0): skipped while size and
  requested present mode are unchanged (`RenderLoop::requested_present_mode`).
- `stock_resolution_display::sync` (4.2%) and `stock_resolution_popup::install` (3.6%) walked the whole object
  table with `is_a` every frame: popup only in menus, display sync every 60th tick outside menus.
- `is_a_named` interned the class name each call (2.7% -> 1.4%): thread-local name-index cache.
- Arena bind groups (11% incl. destroy): frame-uniform and texture groups deduplicated per submit, redundant
  pipeline/bind-group binds skipped, and the five draw pipelines (line, point, tile, gouraud, complex) now use
  explicit layouts (`draw::ExplicitLayouts`) with a dynamic offset on group 1, so one draw-params bind group per
  window size serves the whole submit. The single-call record paths bind group 1 with offset `[0]`.
  `cargo test -p hp2-wgpu --lib -- --ignored` (78 real-adapter tests) passes on Windows.
- Gameplay now mostly p50 8.2-8.4 ms (120 fps vsync) in the Willow corridor; heavy views/cutscenes 10-20 ms.
Remaining (third profile): occlusion ~11-14%, world draw, texture bind groups ~6% (per-submit; a cross-frame
cache needs texture-lifetime tracking), script function lookup by name (`find_object_function_by_name`) ~1.6%,
`cleanup_destroyed_direct` ~4%, ~34% outside libmain (driver submit/present, allocator).

## Session 6c (2026-11-25): Whomping Willow view (26 ms -> 19.4 ms)

Benchmark that needs no user: `hp2.args` = `hp2_game` + `Adv1Willow.unr`, `hp2.env` adds `HP2_NO_AUTOMENU=1`,
`HP2_START_MENU=0`, `HP2_FRAME_TIMING=1`, `HP2_PROFILE=20`, `HP2_PROFILE_DELAY=55`; launch, then
`adb shell input keyevent KEYCODE_ENTER` at ~22 s, ~30 s and ~38 s skips both cutscenes and leaves Harry facing the
Willow (rain particles, skeletal tree). Steps, frame p50 at the Willow:
- 26 ms: start of session.
- 22 ms: texture bind groups cached across frames (`draw::TextureBindCache`, key = layout + view/sampler clones,
  wgpu compares by identity; entries unused for 240 frames dropped), particle-list state single lookup with an
  address hasher (`particle_list_owner::ParticleLists`).
- 20.4 ms: `CoreAccess::find_field` memoized (`field_cache`, reset when `object_free_epoch` or object count
  changes); the VM looks script functions up by name on every call.
- 19.9 ms: `MemStackOwner::push_bytes` inline bump fast path (span/scene allocations in occlusion).
- 19.4 ms: mesh stat timers (`stat_start`/`surface_timer_*`, two clock reads per section) only run once a `stat`
  display has been toggled (`render_owner::STATS_REQUESTED`).
Remaining at the Willow: wgpu encode+submit+present (`unlock_frame`) ~22% (candidate: move to a render thread),
occlusion ~12.6%, actor meshes ~10.6%, particles ~7.7%, BSP surfaces ~9.5%, per-frame dynamic lightmap uploads
~2% (wand light), level tick ~5%.

## Fireplace fire froze at high frame rates (fixed 2026-11-25, pre-existing engine bug)

Symptom (slot 3, Gryffindor common room): after moving the camera the fireplace fire stops for ~1-3 s while the
cauldron smoke keeps moving. Not caused by the optimisations themselves, only exposed by them: the fire's
ParticleFX has `Age` = 353786 s (pre-aged in the map/save). One `f32` ulp there is 31 ms, so at 8-10 ms frames
`Age += DeltaSeconds` rounds away, `Update(0)` computes `Step = Age - ElapsedTime = 0` and nothing moves; the old
24 ms frames sometimes rounded up, so it looked fine. Fix in `particle_fx.rs`: `accumulate_age` (compensated sum,
per-emitter carry so no time is lost) and `take_pending_step` (Update uses the exact f64 time ticked since the last
update instead of the ulp-quantised `Age - ElapsedTime`; fresh emitters with `ElapsedTime == 0` keep the original
formula). Found with an on-device `screenrecord` + frame diff of the fire region (camera still) and a temporary
per-emitter log; an 8 ms sleep per frame made the freeze disappear, which pointed at frame-time precision.
Other float `Age`/time accumulators with large values may have the same issue at high fps.

## Session 7 (2026-11-26): use-after-free in object teardown (exit and GC), engine log, stream retries

- **Exit "crash"** (`Class metadata is not initialized`, crash log on every quit after a level change): the
  descending free pass in `CoreOwner::pre_exit` (core_access.rs) finalized each object right before freeing it.
  After level changes recycled slots put map actors (SnailTrail, firecrabSmall, TorchFire, ...) *below* their
  map-package class, so the class was freed first and its instances then read freed memory in `class_ops`.
  Fix: finalize every object in one pass, then free. The GC purge (`object_lifecycle::purge_garbage_with`) had
  the same order for doomed map classes + actors at level switches (usually "worked" because the freed memory was
  still intact; a plausible cause of the unexplained transition crash/hang of 2026-11-26 06:23): it now runs
  `PurgeOps::finalize_object` (DirectGc -> `finalize_slot`) over all doomed objects before the delete pass.
  Teardown errors are logged per object as `HP2_PRE_EXIT <phase> index=.. object=..`.
- **Engine log on Android** is now `<app>/harry-potter-2/Logs/HarryPotter2.log` (User/ is 0700, adb can't read it);
  pull with `adb exec-out cat ... | iconv -f UTF-16LE -t UTF-8`.
- **Debug aid** `HP2_DEBUG_TRAVEL=MapA.unr,MapB.unr` (+ `HP2_DEBUG_TRAVEL_TICKS`, default 900) in hp2.env runs
  `open <map>` per interval, then `exit` (same appRequestExit path as Quit Game). Empty value = just exit.
  Repro used: start menu Continue + slot 3, travel Grandstaircase_hub -> Ch1Rictusempra, exit.
- **"Failed to register sound"** spam is original behaviour (32-stream pool, `ALAudioSubsystem.cpp`; ambients are
  admitted by priority, the quietest lose). Hub holders: several instances each of AMB_GStaircase1/2, torch01,
  AMB_room_tone, AMB_classroom_quiet + Transient sounds (first 3 exhaustions log `Streams in use: ...`).
  `register_xa` now fails before creating/priming a file stream when no slot is free (same log lines, no I/O).

## Session 8 (2026-11-26): vendor Yes/No taps, challenge hourglass size, pause button size

- **Vendor Yes/No did not react to taps** (all wide canvases, desktop 16:9 too). `VendorManager.IsMouseOverVendorButton`
  compares `Console.MouseX * Root.GUIScale` with the full-frame HUD canvas, but `RenderUWindow` copies
  `Viewport.WindowsMouseX` while `game_tick::draw::console_block` has shifted it by the centred 4:3 region offset
  (546 px on 2800x1280). Measured: finger (1874,374) -> MouseX 497.8 (= (1874-546)/2.667). Fix:
  `ui_vendor::restore_full_frame_pointer`, called from `game_draw_owner::console_event_post_render` after the
  console drew: while `bVendorBar` is set and the folio is closed, MouseX/MouseY are stored back in full-frame
  units (`(WindowsMouse + region offset) / GUIScale`). Canvas `OrgX` is already reset by UWindow at that point, so
  the offset is recomputed from `fx/fy` and the console scale. Verified on the phone: slot 3 (Entrance Hall)
  starts at the vendor; one tap on No closes the bar.
- **Challenge hourglass too big**: `ChallengeScoreManager` scales by `SizeX/640` (4.4 on the phone).
  `ui_challenge_score::wide_fit` caps it to `min(w/640, h/480)` (identical on 4:3), re-anchors the
  script position around the top centre (`fit_position`), and `fitted_font` picks a smaller console font so the
  digits stay inside the plaques. Verified in `Ch1Rictusempra.unr`.
- Pause button radius 0.06 -> 0.07 (same as MAP/POTION/SKIP).
- `cargo test -p hp2-engine` does not build on the Windows host (`hp2-bootstrap-paths` is unix-only), so the
  new `assert_view` checks in `ui_challenge_score.rs` were not run; `hp2-platform` touch tests pass.
- CAST glyph mirrored horizontally (sparkle top-left, handle bottom-right; pixel fallback too) and the button now
  carries the stick's four direction marks (`touch_atlas::direction_marks`) to show it can be held and dragged.
- Frame limit checked on the phone: Video page "Frame limit" 30 FPS -> counter 29 while the panel stays at 120 Hz
  (`preferFastestRefreshRate`); no change needed.

## Session 9 (2026-11-27): game controller, broom touch layout

Tested with a GameSir X5 Lite (USB-C phone clamp) on the test phone.

- **Pad detection**: the existing SDL GameController layer (`hp2-platform/src/game_controller.rs`)
  works on Android as is; SDL's Java `SDLControllerManager` reports the pad. Two fixes:
  `SDL_ACCELEROMETER_AS_JOYSTICK=0` is now a default in `hp2-android/src/lib.rs` (SDL listed the
  accelerometer as joystick 0, so it took the `JoystickNumber=0` slot and tilting fed `JoyX/JoyY`),
  and `open_configured` falls back to the first recognized controller. Hot-plug works. hp2.log shows
  `HP2_PAD opened #N "<name>" (direct=..)` or `HP2_PAD none opened at start (N joysticks, ...)`.
  Note: an idle pad switches itself off, and then SDL simply lists 0 joysticks; this is not an
  HIDAPI problem (`SDL_JOYSTICK_HIDAPI` stays at SDL's default).
- **Direct mode** (`game_controller::direct()`, default on Android, `HP2_PAD_DIRECT=0|1`): the stock
  `DefUser.ini` leaves every `Joy*` button unbound and the stick axes are ~150x weaker than the
  keyboard aliases, so outside menus the pad drives the same keys as the touch controls:
  left stick -> W/A/S/D with hysteresis (`walk_events`, once per pump frame), right stick ->
  per-frame mouse look through the touch-look accumulator (`look_step`, rate 1.1/0.6 window heights
  per second at full deflection, times the `GamepadLookSensitivity` option), RT -> LeftMouse (cast),
  A -> Ctrl (jump), B -> Q (potion), X -> Enter (skip cutscene), Y -> Space (duel spell cycle),
  LB/LT/RB -> 1/2/3 (duel spells), Start -> Escape, Back -> Tab (map), D-pad -> arrow keys.
  Desktop keeps the old `Joy*` mapping. The More options entries `Gamepad` (on/off) and
  `Gamepad look` (look speed) apply to direct mode too.
- **Touch overlay hides while the pad is in use** (`game_controller::in_use`, set by any pad button or
  a stick push, cleared by a finger down).
- **Start menu** (`overlay_input`): D-pad/left stick move the focus, A/Start confirm, B/Back go back;
  the focus highlight now shows on Android when the pad is in use, save cards included.
- **UWindow menus** (pause, folio, options): unchanged pointer model (stick/D-pad move the pointer,
  A clicks, B = Escape), but the game draws no cursor on a touch screen, so `ui_hud::paint_pad_cursor`
  draws a small white dot at `input_pump::menu_pointer_fraction()` while the pad is in use.
- **Broom (Quidditch, flying lessons)**: `touch_controls::Scene.broom` = the player's class is
  `BroomHarry` (`ui_hud::touch_scene`). `BroomHarry.uc` has three steering sources: buttons
  (`bBroomYaw*`/`bBroomPitch*` = arrow keys, +-1), joystick (`aJoyBroomYaw/Pitch` from `JoyX/JoyY`,
  scales with the frame rate) and mouse (`aBroomYaw/Pitch`, a virtual pad that accumulates drags;
  this is what the right-side drag used to drive). On a broom now:
  the left touch stick steers through the arrow keys with first-order sigma-delta PWM
  (`touch_controls::BroomSteer`, stepped once per pump frame by `touch_controls::tick()`), so a
  half-pushed stick holds its key on half the frames; the right side neither looks nor double-tap
  casts; CAST and JUMP are hidden and a GRAB button (open-hand glyph, LeftMouse = `bBroomAction`:
  kick a rival, catch the Snitch) sits mid-height on the right (`from_right 0.36, from_bottom 0.45`).
  The pad uses the same `BroomSteer` for its left stick, sends `JoyX/JoyY` as 0 and does no
  right-stick look while on the broom. Stick up = `bBroomPitchUp`.
- Verified on the phone: pad opens at start and on hot-plug, broom layout and GRAB icon render in
  `Quidditch.unr`. Not verified by me (needs hands on the pad / a real flight): look speed feel,
  broom steering feel and pitch direction, pointer dot alignment with clicks.
- `hp2-platform` tests: 126 pass (new: direct button keys, overlay pad navigation, BroomSteer duty
  cycle, broom scene layout).

## Session 10: setup screen, saves in a user-chosen folder

- New launcher activity `SetupActivity` (Java, no AndroidX); `HP2Activity` is no longer exported
  (`Build/android_dev_run.sh` launches `.SetupActivity`). Three steps: (1) game data found in the app's own
  dirs, checked in order `Android/obb/<pkg>/Retail`, `obb/Data/Retail`, `obb`, `Android/data/<pkg>/files/Retail`,
  `files/harry-potter-2/Data/Retail` (old layout), `files`; (2) "All files access" (`MANAGE_EXTERNAL_STORAGE`;
  READ/WRITE below API 30); (3) saves folder via `ACTION_OPEN_DOCUMENT_TREE` (tree id `primary:rel` ->
  `/storage/emulated/0/rel`), stored in SharedPreferences `hp2_setup/saves_dir`. When all are fine it starts the
  game directly; long-press the icon -> "Game setup" opens the screen anyway.
- Why data is not in a picked folder: shared storage outside the app's own `Android/data|obb` goes through the
  MediaProvider FUSE daemon. Measured time to start menu: 9.5 s from `/sdcard/HP2/Retail` vs 3.2 s from
  `Android/data`. Not the SHA-256 overlay check (~0.6 s either way), and a 64/256 KB stdio buffer in
  `runtime_archive.rs` did not help (reverted).
- `HP2Activity.getArguments()` -> `-datadir=<data>` and `--app-root=<saves folder>`. `SDL_main` removes
  `--app-root=` (`take_app_root`), sets `HP2_APP_ROOT` (new override in `hp2-bootstrap-paths` `app_root`:
  `<root>/User`) and `HP2_CRASH_LOG_DIR=<root>/Logs`. hp2.env `HP2_APP_ROOT` wins.
- One-time migration (`migrate_legacy_user`): if `<root>/User` is missing, the app copies
  `<external>/harry-potter-2/User` there (old folder kept). Needed because neither `adb shell` nor `run-as` can
  read the 0700 User dir on this Android 17 phone.
- Bug fixed: in the cdylib `std::env::args_os()` is empty, so the first extra argument was taken as argv[0]
  and skipped (why old `hp2.args` files start with `hp2_game`). `SDL_main` now inserts `hp2_game`.
- Verified on the test phone: data in `Android/data/com.hp2.game/files/Retail`, saves/logs in a picked
  folder (`/sdcard/HP2/{User,Logs}`), migrated slots load; start menu + save slot path checked.
- With `--app-root` the stdout log is `<root>/Logs/hp2.log` (e.g. `/sdcard/HP2/Logs/hp2.log`); `hp2.env` and
  `hp2.args` stay in `<external files>` (debug only). `SDL_main` now defaults `WGPU_BACKEND=vulkan` (the phone's
  hp2.env used to set it), so no hp2.env is needed for normal play; the phone has none now.

## Session 11 (2026-11-28): Ch2Skurge beam "softlock" is original level design

- Report: in `Ch2Skurge.unr`, after jumping over the wooden beam (from the low side walls) and skurging the two
  ectoplasms behind it, Harry cannot get back over the beam. Not a port bug:
  - The beam is `GridMover0` (Flipendo-pushable, `MoveIncrement` 64) with map-set `CollideType=CT_Box`
    (Radius 384, Width 32, Height 32, at z 416 on a floor at 384). `APawn::Mount` only climbs BSP surfaces with
    `PF_SpecialPoly` (same in `UnPhysic.cpp`), so a box is never climbable.
  - Jump apex = JumpZ^2 / (2 g) = 245^2 / 1024 = 58.6 (retail `HGame.u` JumpZ 245, default ZoneGravity -512);
    the box top is 61.5 above Harry's feet. Measured on the phone: 59.4. `physFalling` matches the C++ line by line.
  - Ectoplasma4/5 (behind the beam, y -1178) have no `Event`; they only block the beam's slide path, so the
    intended order is: skurge them from the near side, then Flipendo the beam from the near side.
- Method kept for reuse: map actor properties can be read with `Build/package79_reference.py`'s `PackageReader`
  (tagged properties after the state-frame prologue when `RF_HasStack`); a temporary `HP2_DEBUG_MOUNT` trace in
  `physic::mount` was used and removed.
- Checked against the "Extended Version" mod (package v107): same situation there.
  `GridMover0` keeps CT_Box 384/32/32, Harry JumpZ 245 / CollisionHeight 42, Ectoplasma4/5 still have no Event,
  GridMover script unchanged. Only differences: `GridMover0.KeyPos[2]=(0,0,-96)` (no script reads `KeyPos[2]`)
  and the Flitwick hint cutscene `CutScene7` in front of the beam got a larger trigger (z 484, r 384, h 64).
  Its script ("cast Skurge to free items that have been trapped by Ectoplasm", camera to the ecto) confirms the
  intended order: skurge from the near side, then Flipendo the beam into the pit behind it (Trigger49/FBeamSFX).
- **Fix (port-only, map files untouched):** the beam is made climbable with Harry's normal ledge grab
  (`APawn::Mount`, climb32/64/96). `crates/hp2-engine/src/level_fixups.rs` runs at the end of
  `game_load_map_owner::load_map` (fresh maps and saved games; errors are logged, never fail the load). It finds
  `GridMover0` (class GridMover) with the retail footprint (BasePos 320,-1024,416, CT_Box 384/32/32; the Extended
  map matches too) and stores it as the level's extra mountable actor; `actor_physics_owner::phys_bsp_surf_special`
  returns true for that actor, so `Mount`'s `PF_SpecialPoly` gate passes. Second gate: a `UBox` line check reports
  the contact point on the box surface (`UnPrim.cpp` ClipPlane "move inward by extent"), not the swept centre a BSP
  trace gives, so `Mount`'s ledge-top trace saw the top 42 units too low (`reject low`); `physic::mount` adds
  `extent.z` to that hit when its actor is the extra mountable one. Both are faithful original behaviour, which is
  why boxes are never climbable in HP2. The slot is reset on every load and only compared, never dereferenced. Log line:
  `HP2_LEVEL_FIX Ch2Skurge beam mountable`.
  Earlier attempts may survive in saved games and are undone on load: a beam lowered by 5 (CollisionHeight 27,
  BasePos z 411) is restored to 416/32, and an invisible `Effects` blocker tagged `HP2SkurgeBeamBlock` has its
  collision switched off. (Spawning notes: `Info` is abstract in retail, Keypoint/BlockPlayer are bStatic,
  `Effects` must be loaded with `static_load_class`.) User-verified on the phone: Harry grabs and pulls up onto the
  beam from either side (the lowered-beam variant also worked, but the grab was preferred).
