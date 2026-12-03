//! Runtime fixes for retail level-design softlocks, applied after `LoadMap` without editing the
//! map files.
//!
//! **Ch2Skurge beam.** The wooden beam `GridMover0` (Flipendo-pushable, map-set `CT_Box` collision
//! 768x64x64 standing on the floor at z 384) is meant to be pushed into the pit behind it after
//! skurging the two ectoplasms that block its path. Its top (448) is 61.5 units above Harry's feet,
//! higher than his jump (58.6 = JumpZ 245^2 / (2 * 512)), and a box is never mountable; from the
//! low walls beside it he can still jump over, and once he skurges the ectoplasms from the far side
//! he cannot get back to push the beam: a softlock in the original game too.
//!
//! The fix lets Harry grab the beam like any climbable ledge: `APawn::Mount` (the jump/walk
//! "pull up" with the climb32/64/96 animations) only accepts BSP surfaces flagged `PF_SpecialPoly`,
//! and a `CT_Box` mover never yields one. `is_extra_mountable` marks this one actor as mountable
//! for the native surface check; the rest of `Mount` (ledge-top trace, clearance) runs unchanged.
//!
//! The beam is recognised by name, class and exact retail geometry, so the fix applies to fresh
//! loads and saved games (package `Save0`) and to the Extended map, and leaves any other map alone.
//!
//! Earlier builds changed the level instead, and saved games may still carry that: a beam lowered
//! by 5 (half height 27) is restored, and an invisible blocker over the beam (tag
//! `HP2SkurgeBeamBlock`) has its collision switched off.

use std::cell::Cell;
use std::ffi::c_void;

use hp2_abi::engine::generated::{AActor, AMover, ULevel, UObject};
use hp2_core::core_access::{CoreAccess, RuntimeResult};
use hp2_core::name_owner::FindName;

use crate::actor::CT_BOX;

const BEAM_NAME: &str = "GridMover0";
const BEAM_CLASS: &str = "GridMover";
const BEAM_X: f32 = 320.0;
const BEAM_Y: f32 = -1024.0;
const BEAM_Z: f32 = 416.0;
const BEAM_HALF_HEIGHT: f32 = 32.0;
/// Half height of the beam lowered by an earlier build (top 438, location 5 lower).
const LOWERED_HALF_HEIGHT: f32 = 27.0;

thread_local! {
    /// Actor the current level lets pawns mount although it is not BSP (compared, never read).
    static EXTRA_MOUNTABLE: Cell<usize> = const { Cell::new(0) };
}

/// Whether `actor` may be mounted although its collision is not a `PF_SpecialPoly` BSP surface.
pub(crate) fn is_extra_mountable(actor: *mut c_void) -> bool {
    !actor.is_null() && EXTRA_MOUNTABLE.with(Cell::get) == actor as usize
}
const OLD_BLOCKER_TAG: &str = "HP2SkurgeBeamBlock";

fn object_name(access: CoreAccess<'_>, object: *mut c_void) -> String {
    if object.is_null() {
        return String::new();
    }
    let name = i32::from_ne_bytes(unsafe { (*object.cast::<UObject>()).name });
    access
        .name_text(name)
        .map(|text| text.iter().take_while(|&&unit| unit != 0).filter_map(|&unit| char::from_u32(unit)).collect())
        .unwrap_or_default()
}

fn class_name(access: CoreAccess<'_>, object: *mut c_void) -> String {
    object_name(access, unsafe { (*object.cast::<UObject>()).class }.cast())
}

/// Applies every known level fix to the freshly loaded `level`.
///
/// # Safety
/// `level` is null or the live, begun-play `GLevel` owned by `access`.
pub(crate) unsafe fn apply(access: CoreAccess<'_>, level: *mut ULevel) -> RuntimeResult<()> {
    EXTRA_MOUNTABLE.with(|cell| cell.set(0));
    if level.is_null() {
        return Ok(());
    }
    unsafe { skurge_beam(access, level) }
}

/// Whether `actor` is the Ch2Skurge beam with its retail geometry, or lowered by an earlier build
/// (then it is restored first).
unsafe fn is_skurge_beam(access: CoreAccess<'_>, level: *mut ULevel, actor: *mut AActor) -> RuntimeResult<bool> {
    if object_name(access, actor.cast()) != BEAM_NAME || class_name(access, actor.cast()) != BEAM_CLASS {
        return Ok(false);
    }
    let a = unsafe { &*actor };
    let base = unsafe { (*actor.cast::<AMover>()).base_pos };
    let footprint = a.collide_type == CT_BOX
        && a.collision_radius == 384.0
        && a.collision_width == 32.0
        && (base.x, base.y) == (BEAM_X, BEAM_Y);
    if !footprint {
        return Ok(false);
    }
    let drop = BEAM_HALF_HEIGHT - LOWERED_HALF_HEIGHT;
    if a.collision_height == LOWERED_HALF_HEIGHT && base.z == BEAM_Z - drop {
        unsafe {
            let hashed = (*actor).b_collide_actors() && !(*level).hash.is_null();
            if hashed {
                crate::level_owner::hash_remove(access, level, actor, false)?;
            }
            (*actor).location.z += drop;
            (*actor).old_location.z += drop;
            (*actor.cast::<AMover>()).base_pos.z += drop;
            (*actor).collision_height = BEAM_HALF_HEIGHT;
            if hashed {
                crate::level_owner::hash_add(access, level, actor)?;
            }
        }
        eprintln!("HP2_LEVEL_FIX Ch2Skurge lowered beam restored");
        return Ok(true);
    }
    Ok(a.collision_height == BEAM_HALF_HEIGHT && base.z == BEAM_Z)
}

unsafe fn skurge_beam(access: CoreAccess<'_>, level: *mut ULevel) -> RuntimeResult<()> {
    let old_tag = access.intern_str(OLD_BLOCKER_TAG, FindName::Find)?;
    for index in 0..unsafe { crate::level_owner::actor_count(level)? } {
        let actor = unsafe { crate::level_owner::actor_at(level, index) };
        if actor.is_null() {
            continue;
        }
        if old_tag != 0 && i32::from_ne_bytes(unsafe { (*actor).tag }) == old_tag && unsafe { (*actor).b_collide_actors() } {
            unsafe { crate::collision_owner::actor_set_collision(access, actor, false, false, false)? };
            eprintln!("HP2_LEVEL_FIX Ch2Skurge old beam blocker disabled");
            continue;
        }
        if unsafe { is_skurge_beam(access, level, actor)? } {
            EXTRA_MOUNTABLE.with(|cell| cell.set(actor as usize));
            eprintln!("HP2_LEVEL_FIX Ch2Skurge beam mountable");
        }
    }
    Ok(())
}
