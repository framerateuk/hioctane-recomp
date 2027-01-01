//! A "next view" control on top of the game's own view keys: keys 1-4 queue the command "set view" (type 1Eh, `36373`),
//! which writes 0-3 to the word at +929h of the player's craft record (`[B92F8h] + 226E4h + 958h * player`). No key of
//! the game's steps through them.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::mem;

/// The race records' pointer (B92F8h) and the local player's number (BBC8Eh), run-time addresses (0 until the game is
/// loaded).
static RACE: AtomicU32 = AtomicU32::new(0);
static PLAYER: AtomicU32 = AtomicU32::new(0);

pub fn install(m: &crate::Machine) {
    RACE.store(m.img.link(0xb92f8), Relaxed);
    PLAYER.store(m.img.link(0xbbc8e), Relaxed);
}

/// The key (scancode of 1-4) that selects the view after the player's current one (the cockpit, then the chase cameras
/// near to far, round again); None when no race is on. Any thread.
pub fn next_view_key() -> Option<u8> {
    let (race, player) = (RACE.load(Relaxed), PLAYER.load(Relaxed));
    if race == 0 || !crate::profile::hioctane::in_race() || !mem::readable(race, 4) || !mem::readable(player, 4) {
        return None;
    }
    let base = unsafe { mem::rd32(race) };
    let p = unsafe { mem::rd32(player) };
    if base == 0 || p >= 8 {
        return None;
    }
    let at = base.wrapping_add(0x226e4 + 0x958 * p + 0x929);
    if !mem::readable(at, 2) {
        return None;
    }
    let view = unsafe { std::ptr::read_unaligned(at as usize as *const u16) } as u8;
    Some(0x02 + if view < 3 { view + 1 } else { 0 })
}
