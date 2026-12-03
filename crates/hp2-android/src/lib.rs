//! Android shell for the game. SDL's `SDLActivity` loads this library as
//! `libmain.so` and calls `SDL_main` on its own thread; that sets up the
//! app-private environment (HOME, working directory) and then runs the same
//! entry point as the desktop `hp2_game_rust` binary.

#![cfg(target_os = "android")]

use std::ffi::{CStr, c_char, c_int};

unsafe extern "C" {
    fn SDL_AndroidGetExternalStoragePath() -> *const c_char;
    fn SDL_AndroidGetInternalStoragePath() -> *const c_char;
}

fn path_from(raw: *const c_char) -> Option<std::path::PathBuf> {
    if raw.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(raw) }.to_str().ok()?;
    Some(std::path::PathBuf::from(text))
}

/// `/sdcard/Android/data/<package>/files`: where `hp2.log` is written.
fn external_files_dir() -> Option<std::path::PathBuf> {
    path_from(unsafe { SDL_AndroidGetExternalStoragePath() })
}

/// `/data/user/0/<package>/files`: HOME (working directory). Game data sits in the app's own
/// obb or external files dir (found by SetupActivity, passed as `-datadir=`); saves/settings/logs
/// go to the folder the user picked there (`--app-root=`, see `take_app_root`).
fn internal_files_dir() -> Option<std::path::PathBuf> {
    path_from(unsafe { SDL_AndroidGetInternalStoragePath() })
}

unsafe extern "C" {
    fn wcsstr(hay: *const libc::wchar_t, needle: *const libc::wchar_t) -> *const libc::wchar_t;
    fn wcscasecmp(a: *const libc::wchar_t, b: *const libc::wchar_t) -> c_int;
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Removes SetupActivity's `--app-root=<folder>` (the user-chosen saves/logs folder) from the
/// activity arguments; the engine itself never sees it.
fn take_app_root(args: &mut Vec<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    let index = args.iter().position(|arg| arg.to_str().is_some_and(|text| text.starts_with("--app-root=")))?;
    let arg = args.remove(index);
    let root = std::path::PathBuf::from(arg.to_str()?.strip_prefix("--app-root=")?);
    root.is_absolute().then_some(root)
}

/// First start with a user-chosen saves folder: copies the saves/settings of the older layout
/// (`<external>/harry-potter-2/User`, readable only by the app itself) to `<root>/User`. The old
/// folder is left in place as a backup.
fn migrate_legacy_user(root: &std::path::Path) {
    let target = root.join("User");
    let Some(legacy) = external_files_dir().map(|dir| dir.join("harry-potter-2/User")) else { return };
    if target.exists() || !legacy.is_dir() {
        return;
    }
    let staging = root.join("User.migrating");
    let _ = std::fs::remove_dir_all(&staging);
    match copy_tree(&legacy, &staging).and_then(|()| std::fs::rename(&staging, &target)) {
        Ok(()) => eprintln!("HP2_ANDROID migrated saves {} -> {}", legacy.display(), target.display()),
        Err(error) => eprintln!("HP2_ANDROID save migration failed: {error}"),
    }
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// Android discards stdout/stderr; forward both to logcat (tag `hp2`).
fn forward_stdio_to_logcat(log_path: Option<std::path::PathBuf>) {
    let mut fds = [0 as c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    unsafe {
        libc::dup2(fds[1], 1);
        libc::dup2(fds[1], 2);
    }
    let read_fd = fds[0];
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        use std::os::fd::FromRawFd;
        let file = unsafe { std::fs::File::from_raw_fd(read_fd) };
        let mut log = log_path.and_then(|path| std::fs::File::create(path).ok());
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            if let Some(log) = log.as_mut() {
                let _ = log.write_all(&line);
                let _ = log.write_all(b"
");
                let _ = log.flush();
            }
            let mut text = line;
            text.retain(|&byte| byte != 0);
            text.push(0);
            unsafe { __android_log_write(4, c"hp2".as_ptr(), text.as_ptr().cast()) };
        }
    });
}

/// Forwards `log` records (wgpu, Vulkan validation, ...) to stderr, which
/// ends up in hp2.log. Level from `HP2_LOG` (error|warn|info|debug), default warn.
struct StderrLogger(log::LevelFilter);

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.0
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("HP2_LOG {} {}: {}", record.level(), record.target(), record.args());
        }
    }
    fn flush(&self) {}
}

fn install_logger() {
    let level = match std::env::var("HP2_LOG").as_deref() {
        Ok("error") => log::LevelFilter::Error,
        Ok("info") => log::LevelFilter::Info,
        Ok("debug") => log::LevelFilter::Debug,
        _ => log::LevelFilter::Warn,
    };
    let logger = Box::leak(Box::new(StderrLogger(level)));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    // SDL passes HP2Activity.getArguments() after argv[0] ("app_process"): `-datadir=<folder>`
    // and `--app-root=<folder>` from the setup screen. Copied before anything else can touch argv.
    let mut activity_args: Vec<std::ffi::OsString> = (1..argc.max(0) as usize)
        .filter_map(|index| {
            let raw = unsafe { *argv.add(index) };
            path_from(raw).map(std::path::PathBuf::into_os_string)
        })
        .collect();
    // Saves, settings and logs go to the user-chosen folder: `--app-root=/sdcard/HP2` gives
    // `/sdcard/HP2/User` and `/sdcard/HP2/Logs` (hp2.log included). Without it they stay in
    // `<external>/harry-potter-2/...` and `<external>/hp2.log`.
    let app_root = take_app_root(&mut activity_args);
    let stdout_log = match &app_root {
        Some(root) if std::fs::create_dir_all(root.join("Logs")).is_ok() => Some(root.join("Logs/hp2.log")),
        _ => external_files_dir().map(|dir| dir.join("hp2.log")),
    };
    forward_stdio_to_logcat(stdout_log);
    // Debug aid: `<external files>/hp2.env` holds KEY=VALUE lines (e.g.
    // HP2_CAPTURE_FRAMES=...) that become environment variables.
    if let Some(text) = external_files_dir().and_then(|dir| std::fs::read_to_string(dir.join("hp2.env")).ok()) {
        for line in text.lines() {
            if let Some((key, value)) = line.trim().split_once('=')
                && !key.is_empty()
                && !key.starts_with('#')
            {
                unsafe { std::env::set_var(key.trim(), value.trim()) };
            }
        }
    }
    if let Some(files) = internal_files_dir() {
        unsafe {
            std::env::set_var("HOME", &files);
        }
        let _ = std::env::set_current_dir(&files);
    }
    // Game data, saves, settings and logs live in the app's external files dir
    // (`/sdcard/Android/data/<package>/files/harry-potter-2/...`) so they can be copied
    // in and out without root. `HP2_INTERNAL_DATA=1` keeps them in the private dir.
    if std::env::var_os("XDG_DATA_HOME").is_none() && std::env::var_os("HP2_INTERNAL_DATA").is_none() {
        if let Some(external) = external_files_dir() {
            unsafe { std::env::set_var("XDG_DATA_HOME", &external) };
        }
    }
    // `HP2_APP_ROOT` from hp2.env wins over the chosen folder.
    if let Some(root) = app_root.filter(|_| std::env::var_os("HP2_APP_ROOT").is_none()) {
        migrate_legacy_user(&root);
        unsafe {
            std::env::set_var("HP2_APP_ROOT", &root);
            if std::env::var_os("HP2_CRASH_LOG_DIR").is_none() {
                std::env::set_var("HP2_CRASH_LOG_DIR", root.join("Logs"));
            }
        }
    }
    install_logger();
    // Keep the Back button as a key event instead of finishing the activity.
    if std::env::var_os("SDL_ANDROID_TRAP_BACK_BUTTON").is_none() {
        unsafe { std::env::set_var("SDL_ANDROID_TRAP_BACK_BUTTON", "1") };
    }
    // Always landscape, even with auto-rotate off: without this hint SDL requests FULL_USER
    // (honours the rotation lock, allows portrait) when the engine creates its resizable window.
    if std::env::var_os("SDL_IOS_ORIENTATIONS").is_none() {
        unsafe { std::env::set_var("SDL_IOS_ORIENTATIONS", "LandscapeLeft LandscapeRight") };
    }
    // SDL otherwise lists the accelerometer as joystick 0: it would take the `JoystickNumber=0`
    // slot (tilting the phone feeding JoyX/JoyY) and push a real gamepad to index 1.
    // The window is created with SDL_WINDOW_VULKAN and the port is only tested on Vulkan; without
    // this the default backend set also lets wgpu pick GLES.
    if std::env::var_os("WGPU_BACKEND").is_none() {
        unsafe { std::env::set_var("WGPU_BACKEND", "vulkan") };
    }
    if std::env::var_os("SDL_ACCELEROMETER_AS_JOYSTICK").is_none() {
        unsafe { std::env::set_var("SDL_ACCELEROMETER_AS_JOYSTICK", "0") };
    }
    if std::env::var_os("HP2_SELFTEST").is_some() {
        let wide = |text: &str| -> Vec<libc::wchar_t> {
            text.chars().map(|ch| ch as libc::wchar_t).chain([0]).collect()
        };
        let hay = wide("STARTUP.UNR?NAME=PLAYER");
        let needle = wide("STARTUP");
        let found = unsafe { wcsstr(hay.as_ptr(), needle.as_ptr()) };
        let index = if found.is_null() { -1 } else { unsafe { found.offset_from(hay.as_ptr()) } };
        let cmp = unsafe { wcscasecmp(wide("abc").as_ptr(), wide("ABC").as_ptr()) };
        let miss = unsafe { wcsstr(hay.as_ptr(), wide("AUTOPLAY").as_ptr()) };
        eprintln!("HP2_SELFTEST wcsstr index={index} wcscasecmp={cmp} miss_null={}", miss.is_null());
    }
    // SDLActivity's Java thread has a ~1 MB stack; the script VM recurses
    // deeply on level load, so run the game on a thread with a desktop-sized
    // (or larger) stack. `run` ends in `process::exit`, so join never returns.
    // Debug aid: `<external files>/hp2.args` holds one extra argument per line
    // (e.g. a map URL such as `PrivetDr.unr`).
    // hp2.args comes first so a debug `-datadir=` there wins (the engine takes the first one).
    let mut extra_args: Vec<std::ffi::OsString> = external_files_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join("hp2.args")).ok())
        .map(|text| text.lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect())
        .unwrap_or_default();
    extra_args.extend(activity_args);
    // A cdylib on Android sees an empty `std::env::args_os()`, so the first extra argument would
    // stand in for argv[0] and be skipped by the engine; supply the program name (older hp2.args
    // files already start with it).
    if std::env::args_os().next().is_none() && extra_args.first().is_none_or(|first| first != "hp2_game") {
        extra_args.insert(0, "hp2_game".into());
    }
    eprintln!("HP2_ANDROID args {extra_args:?}");
    let game = std::thread::Builder::new()
        .name("hp2-main".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            profiler::start_for_current_thread();
            hp2_game::run_with_args(&extra_args)
        });
    if let Ok(game) = game {
        let _ = game.join();
    } else {
        hp2_game::run();
    }
    0
}

/// Debug aid: a tiny sampling profiler for the game thread, since vendor kernels may refuse perf
/// events to apps (`simpleperf`: "cpu-clock is not supported"). `HP2_PROFILE=<seconds>` in
/// `hp2.env` (optionally `HP2_PROFILE_DELAY=<seconds>`, default 45) sends the game thread SIGPROF
/// about every millisecond and records the interrupted PC and link register; the samples are
/// written to `<external files>/hp2_profile.txt` with libmain's load base for `llvm-addr2line`.
mod profiler {
    use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};

    /// Recorded per sample: PC, LR and up to `DEPTH - 2` frame-pointer return addresses.
    const DEPTH: usize = 24;
    const CAPACITY: usize = 40_000;
    static SAMPLES: [AtomicU64; CAPACITY * DEPTH] = [const { AtomicU64::new(0) }; CAPACITY * DEPTH];
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static TARGET: AtomicI32 = AtomicI32::new(0);
    /// Highest address of the game thread's stack region (approximate: a local near its start).
    static STACK_TOP: AtomicU64 = AtomicU64::new(0);
    const STACK_SPAN: u64 = 256 * 1024 * 1024;

    extern "C" fn on_sample(_signal: libc::c_int, _info: *mut libc::siginfo_t, context: *mut libc::c_void) {
        if context.is_null() {
            return;
        }
        let index = COUNT.fetch_add(1, Ordering::Relaxed);
        if index >= CAPACITY {
            return;
        }
        let slot = &SAMPLES[index * DEPTH..(index + 1) * DEPTH];
        // SAFETY: the kernel passes the interrupted thread's ucontext. The frame-pointer walk only
        // reads 16-byte records inside the game thread's own stack range, strictly upwards.
        unsafe {
            let mc = &(*context.cast::<libc::ucontext_t>()).uc_mcontext;
            slot[0].store(mc.pc, Ordering::Relaxed);
            slot[1].store(mc.regs[30], Ordering::Relaxed);
            let top = STACK_TOP.load(Ordering::Relaxed);
            let mut fp = mc.regs[29];
            let mut depth = 2;
            while depth < DEPTH && fp % 16 == 0 && fp > top.saturating_sub(STACK_SPAN) && fp + 16 <= top {
                let record = fp as *const u64;
                let next = record.read();
                let ret = record.add(1).read();
                slot[depth].store(ret, Ordering::Relaxed);
                depth += 1;
                if next <= fp {
                    break;
                }
                fp = next;
            }
            if depth < DEPTH {
                slot[depth].store(0, Ordering::Relaxed);
            }
        }
    }

    pub fn start_for_current_thread() {
        let Some(seconds) = std::env::var("HP2_PROFILE").ok().and_then(|v| v.parse::<u64>().ok()) else { return };
        let delay = std::env::var("HP2_PROFILE_DELAY").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(45);
        // SAFETY: gettid has no preconditions.
        TARGET.store(unsafe { libc::gettid() }, Ordering::Relaxed);
        let marker = 0u8;
        STACK_TOP.store(std::ptr::addr_of!(marker) as u64 + 64 * 1024, Ordering::Relaxed);
        // SAFETY: installs a handler that only touches atomics; SA_RESTART keeps syscalls going.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_sample as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
        }
        let _ = std::thread::Builder::new().name("hp2-profiler".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(delay));
            eprintln!("HP2_PROFILE sampling {seconds} s");
            let end = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
            let tid = TARGET.load(Ordering::Relaxed);
            while std::time::Instant::now() < end {
                // SAFETY: signals a thread of this process.
                unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, libc::SIGPROF) };
                std::thread::sleep(std::time::Duration::from_micros(1000));
            }
            write_report();
        });
    }

    fn write_report() {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        // SAFETY: a function address is a valid dladdr subject.
        unsafe { libc::dladdr(write_report as *const libc::c_void, &mut info) };
        let count = COUNT.load(Ordering::Relaxed).min(CAPACITY);
        let mut text = format!("base {:#x}
", info.dli_fbase as usize);
        for i in 0..count {
            let slot = &SAMPLES[i * DEPTH..(i + 1) * DEPTH];
            let frames: Vec<String> = slot.iter().map(|a| a.load(Ordering::Relaxed)).take_while(|&a| a != 0).map(|a| format!("{a:#x}")).collect();
            text.push_str(&frames.join(" "));
            text.push('\n');
        }
        if let Some(dir) = super::external_files_dir() {
            let _ = std::fs::write(dir.join("hp2_profile.txt"), text);
        }
        eprintln!("HP2_PROFILE wrote {count} samples");
    }
}
