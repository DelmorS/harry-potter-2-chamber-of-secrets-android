//! Player-facing save slots (`Save/Slot1` .. `Save/Slot3`).
//!
//! The engine already isolates everything a save needs per `SaveSlotPath`: `Save0.usa`, the hub
//! files `Save<n><hub>.usa` and the persistent-actor cache in `<slot>/cache` (the original game
//! selected one at start-up with `SAVESLOT=<n>`). A player slot is that mechanism chosen at run
//! time: `start_menu` points `System.SaveSlotPath` at the slot's directory, so book autosaves
//! (`SaveGame(0)`), `LoadGame 0` and the cache all follow without touching any save/load code.
//!
//! Each slot directory also carries `slot.meta`, a tiny text file written at every save (map name
//! and time) that the start menu lists. It never affects loading.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Number of slots the start menu offers.
pub(crate) const SLOT_COUNT: u32 = 3;
const SAVE_FILE: &str = "Save0.usa";
const META_FILE: &str = "slot.meta";

/// What the start menu shows for one slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SlotInfo {
    pub number: u32,
    pub occupied: bool,
    /// Map file name from the last save, empty when unknown.
    pub level: String,
    /// Unix seconds of the last save.
    pub saved_at: Option<i64>,
}

pub(crate) fn slot_dir(root: &Path, number: u32) -> PathBuf {
    root.join(format!("Slot{number}"))
}

/// Whether `dir` is one of the directories `start_menu` selects.
pub(crate) fn is_player_slot(dir: &Path) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.strip_prefix("Slot").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=SLOT_COUNT).contains(&n))
}

fn parse_meta(text: &str) -> (String, Option<i64>) {
    let mut level = String::new();
    let mut time = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("level=") {
            level = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("time=") {
            time = value.trim().parse().ok();
        }
    }
    (level, time)
}

/// Reads one slot from disk. A slot is occupied when its `Save0.usa` is non-empty.
pub(crate) fn inspect(root: &Path, number: u32) -> SlotInfo {
    let dir = slot_dir(root, number);
    let save = fs::metadata(dir.join(SAVE_FILE)).ok().filter(|m| m.len() > 0);
    let Some(save) = save else {
        return SlotInfo { number, occupied: false, level: String::new(), saved_at: None };
    };
    let (level, time) = fs::read_to_string(dir.join(META_FILE)).map(|t| parse_meta(&t)).unwrap_or_default();
    let modified = save
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok());
    SlotInfo { number, occupied: true, level, saved_at: time.or(modified) }
}

pub(crate) fn list(root: &Path) -> Vec<SlotInfo> {
    (1..=SLOT_COUNT).map(|n| inspect(root, n)).collect()
}

/// Records what the save about to be written contains. Failure only costs the menu its caption.
pub(crate) fn write_meta(dir: &Path, level: &str) -> std::io::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let text = format!("time={now}\nlevel={}\n", level.replace(['\r', '\n'], " "));
    let stage = dir.join(format!("{META_FILE}.tmp"));
    fs::write(&stage, text)?;
    fs::rename(stage, dir.join(META_FILE))
}

/// Removes everything a previous game left in a slot: package files, backups, the meta file and
/// the persistent-actor cache. Only regular files with the engine's own names are touched.
pub(crate) fn wipe(dir: &Path) -> std::io::Result<()> {
    let owned = |name: &str| {
        name == META_FILE || name == format!("{META_FILE}.tmp") || name.contains(".usa")
            || name.starts_with(crate::music_resume::MUSIC_FILE)
    };
    for folder in [dir.to_path_buf(), dir.join("cache")] {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let in_cache = folder != dir;
            if entry.file_type().is_ok_and(|t| t.is_file()) && (in_cache || owned(&name)) {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

/// Creates the slot directory (and its cache), emptying it first for a new game, and returns it.
/// The caller points `System.SaveSlotPath` at the result.
pub(crate) fn prepare(root: &Path, number: u32, fresh: bool) -> std::io::Result<PathBuf> {
    if !(1..=SLOT_COUNT).contains(&number) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "save slot out of range"));
    }
    let dir = slot_dir(root, number);
    fs::create_dir_all(dir.join("cache"))?;
    if fresh {
        wipe(&dir)?;
    }
    Ok(dir)
}

/// "Entryhall_hub.unr" -> "Entry Hall", unknown maps -> a tidied file name.
pub(crate) fn friendly_level(map: &str) -> String {
    let stem = map.rsplit(['/', '\\']).next().unwrap_or(map);
    let stem = stem.split('.').next().unwrap_or(stem);
    const KNOWN: &[(&str, &str)] = &[
        ("privetdr", "Privet Drive"),
        ("adv1willow", "Whomping Willow"),
        ("ch1rictusempra", "Rictusempra Lesson"),
        ("ch2skurge", "Skurge Lesson"),
        ("adv3dungeonquest", "Dungeon"),
        ("ch3diffindo", "Diffindo Lesson"),
        ("adv4greenhouse", "Greenhouse"),
        ("adv6goyle", "A Bit of Goyle"),
        ("adv7slythcomroom", "Slytherin Common Room"),
        ("ch4spongify", "Spongify Lesson"),
        ("adv8forest", "Forbidden Forest"),
        ("adv9aragog", "Aragog"),
        ("adv11acorridor", "Corridor of Secrets"),
        ("adv11bsecrets", "Corridor of Secrets"),
        ("adv12chamber", "Chamber of Secrets"),
        ("quidditch_intro", "Quidditch Lesson"),
        ("quidditch", "Quidditch"),
        ("arena", "Wizard Dueling"),
        ("beanrewardroom", "Bean Bonus"),
        ("entryhall_hub", "Entrance Hall"),
        ("grandstaircase_hub", "Grand Staircase"),
        ("grounds_hub", "Hogwarts Grounds"),
        ("grounds_night", "Grounds at Night"),
        ("ch7gryffindor", "Gryffindor Challenge"),
    ];
    let key = stem.to_ascii_lowercase();
    if let Some((_, name)) = KNOWN.iter().find(|(k, _)| *k == key) {
        return (*name).to_owned();
    }
    stem.replace('_', " ")
}

/// "2026-11-24 18:30" in local time; unix only (the engine's supported hosts).
pub(crate) fn format_time(seconds: i64) -> String {
    #[cfg(unix)]
    {
        let time = seconds as libc::time_t;
        // SAFETY: `localtime_r` writes only into the zeroed `tm` we own.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
            return String::new();
        }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
    }
    #[cfg(not(unix))]
    {
        let _ = seconds;
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hp2-save-slots-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn empty_slots_are_unoccupied() {
        let root = temp("empty");
        assert!(list(&root).iter().all(|s| !s.occupied));
        assert_eq!(list(&root).len(), SLOT_COUNT as usize);
    }

    #[test]
    fn saved_slot_reports_meta() {
        let root = temp("meta");
        let dir = slot_dir(&root, 2);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SAVE_FILE), b"package").unwrap();
        write_meta(&dir, "Entryhall_hub.unr").unwrap();
        let info = inspect(&root, 2);
        assert!(info.occupied);
        assert_eq!(info.level, "Entryhall_hub.unr");
        assert!(info.saved_at.is_some());
        assert!(!inspect(&root, 1).occupied);
    }

    #[test]
    fn zero_length_save_is_not_a_game() {
        let root = temp("zero");
        let dir = slot_dir(&root, 1);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SAVE_FILE), b"").unwrap();
        assert!(!inspect(&root, 1).occupied);
    }

    #[test]
    fn wipe_removes_saves_and_cache_but_not_foreign_files() {
        let root = temp("wipe");
        let dir = slot_dir(&root, 3);
        fs::create_dir_all(dir.join("cache")).unwrap();
        for name in ["Save0.usa", "Save0.usa.bak", "Save00.usa", "slot.meta"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        fs::write(dir.join("cache").join("Entry_pa.usa"), b"x").unwrap();
        fs::write(dir.join("keep.txt"), b"x").unwrap();
        wipe(&dir).unwrap();
        assert!(!dir.join("Save0.usa").exists() && !dir.join("Save0.usa.bak").exists());
        assert!(!dir.join("Save00.usa").exists() && !dir.join("slot.meta").exists());
        assert!(!dir.join("cache").join("Entry_pa.usa").exists());
        assert!(dir.join("keep.txt").exists());
    }

    #[test]
    fn player_slot_directories_are_recognised() {
        assert!(is_player_slot(Path::new("/x/Save/Slot2")));
        assert!(!is_player_slot(Path::new("/x/Save")));
        assert!(!is_player_slot(Path::new("/x/Save/Slot9")));
    }

    #[test]
    fn level_names_are_friendly() {
        assert_eq!(friendly_level("Entryhall_hub.unr"), "Entrance Hall");
        assert_eq!(friendly_level("Maps\\PrivetDr.unr"), "Privet Drive");
        assert_eq!(friendly_level("Some_new_map.unr"), "Some new map");
    }
}
