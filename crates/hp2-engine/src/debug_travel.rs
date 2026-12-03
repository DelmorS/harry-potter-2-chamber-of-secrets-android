//! Debug aid: scripted map travel for reproducing level-switch and shutdown bugs without input.
//!
//! `HP2_DEBUG_TRAVEL=MapA.unr,MapB.unr` runs `open <map>` for each entry, one every
//! `HP2_DEBUG_TRAVEL_TICKS` engine ticks (default 900), then `exit`. The commands go through
//! `UGameEngine::Exec`, so `open` is the deferred client travel a console command would start
//! and `exit` is the same `appRequestExit` path as the in-game "Quit Game" button.

use std::cell::RefCell;

use hp2_abi::engine::generated::UGameEngine;
use hp2_core::core_access::{CoreAccess, RuntimeResult};

struct Plan {
    commands: Vec<String>,
    interval: u32,
    ticks: u32,
}

thread_local! {
    static PLAN: RefCell<Option<Plan>> = RefCell::new(load());
}

fn load() -> Option<Plan> {
    let maps = std::env::var("HP2_DEBUG_TRAVEL").ok()?;
    let mut commands: Vec<String> = maps
        .split(',')
        .map(str::trim)
        .filter(|map| !map.is_empty())
        .map(|map| format!("open {map}"))
        .collect();
    commands.reverse();
    commands.insert(0, "exit".to_owned());
    let interval = std::env::var("HP2_DEBUG_TRAVEL_TICKS").ok().and_then(|v| v.parse().ok()).unwrap_or(900);
    Some(Plan { commands, interval, ticks: 0 })
}

/// Runs the next scripted command once its tick interval has elapsed.
///
/// # Safety
/// `engine` is the live Core-owned GameEngine; called between ticks, not mid-render.
pub(crate) unsafe fn tick(access: CoreAccess<'_>, engine: *mut UGameEngine) -> RuntimeResult<()> {
    let Some(command) = PLAN.with_borrow_mut(|plan| {
        let plan = plan.as_mut()?;
        plan.ticks += 1;
        if plan.ticks < plan.interval {
            return None;
        }
        plan.ticks = 0;
        plan.commands.pop()
    }) else {
        return Ok(());
    };
    eprintln!("HP2_DEBUG_TRAVEL {command}");
    let text: Vec<u32> = command.chars().map(u32::from).chain([0]).collect();
    let mut sink = |_: &[u32]| Ok(());
    unsafe { crate::game_engine_owner::exec(access, engine, text.as_ptr(), &mut sink) }.map(|_| ())
}
