//! Restores the location music after a saved game is loaded.
//!
//! Level music is started only by `NewMusicTrigger`/`MusicTrigger` actors, whose
//! "already played" state is transient: a loaded save comes back with every trigger
//! reset and the player already past it, so the level stays silent until the next
//! trigger. Within one session the old music simply keeps playing across the load;
//! after a restart (start menu Continue) nothing plays at all.
//!
//! Every successful `PlayMusic` is remembered in the player slot (`slot.music`).
//! `LoadGame` arms a restore; once the new level has run for a moment and neither a
//! script started music nor any music voice is still playing, the remembered song
//! starts with a fade-in.

use hp2_abi::engine::generated::{UEngine, UGameEngine};
use hp2_core::core_access::{CoreAccess, RuntimeResult};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const MUSIC_FILE: &str = "slot.music";
/// How long the loaded level runs before the restore checks for music (seconds).
const SETTLE_SECONDS: f32 = 1.5;
const FADE_IN_SECONDS: f32 = 2.0;

/// Bumped by every successful `PlayMusic`.
static GENERATION: AtomicU64 = AtomicU64::new(0);

struct Pending {
    song: String,
    generation: u64,
    old_level: usize,
    waited: f32,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn player_slot_dir(access: CoreAccess<'_>) -> Option<PathBuf> {
    let dir = crate::game_init_owner::system_path(access, true).ok()?;
    crate::save_slots::is_player_slot(&dir).then_some(dir)
}

/// Called after a `PlayMusic` started `song`.
pub(crate) fn note_play(access: CoreAccess<'_>, song: &str) {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    if song.is_empty() || song.eq_ignore_ascii_case("none") { return; }
    let Some(dir) = player_slot_dir(access) else { return };
    let stage = dir.join(format!("{MUSIC_FILE}.tmp"));
    if std::fs::write(&stage, song.replace(['\r', '\n'], "")).is_ok() {
        let _ = std::fs::rename(stage, dir.join(MUSIC_FILE));
    }
}

/// Called when `LoadGame` starts travelling to the saved level.
pub(crate) fn arm(access: CoreAccess<'_>, engine: *mut UGameEngine) {
    let Some(dir) = player_slot_dir(access) else { return };
    let Ok(song) = std::fs::read_to_string(dir.join(MUSIC_FILE)) else { return };
    let song = song.trim().to_owned();
    if song.is_empty() { return; }
    let old_level = if engine.is_null() { 0 } else { unsafe { (*engine).g_level as usize } };
    let generation = GENERATION.load(Ordering::Relaxed);
    *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some(Pending { song, generation, old_level, waited: 0.0 });
}

/// Runs once per engine tick after the game tick.
///
/// # Safety
/// `engine` is the live canonical game engine.
pub(crate) unsafe fn tick(access: CoreAccess<'_>, engine: *mut UGameEngine, delta: f32) -> RuntimeResult<()> {
    let mut guard = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    let Some(pending) = guard.as_mut() else { return Ok(()) };
    if engine.is_null() { return Ok(()); }
    if GENERATION.load(Ordering::Relaxed) != pending.generation {
        // The loaded level started its own music.
        *guard = None;
        return Ok(());
    }
    let level = unsafe { (*engine).g_level as usize };
    if level == 0 || level == pending.old_level { return Ok(()); }
    pending.waited += delta.clamp(0.0, 0.1);
    if pending.waited < SETTLE_SECONDS { return Ok(()); }
    let song = std::mem::take(&mut pending.song);
    *guard = None;
    drop(guard);
    let Some(engine) = std::ptr::NonNull::new(engine.cast::<UEngine>()) else { return Ok(()) };
    let audio = crate::audio_owner::engine_audio(access, engine)?;
    if crate::audio_owner::music_active(access, audio.as_ptr())? { return Ok(()); }
    eprintln!("HP2_MUSIC restoring '{song}' after load");
    crate::audio_owner::play_music(access, audio.as_ptr(), &song, FADE_IN_SECONDS)?;
    Ok(())
}
