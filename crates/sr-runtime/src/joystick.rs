//! Virtual PC gameport joystick.
//!
//! A real gameport (port 201h) is read by timing a one-shot: the game writes the port and counts loop iterations until
//! each axis bit drops, with interrupts disabled. That cannot work on Windows (and would cost thousands of traps per
//! frame), so the game's timing loops are replaced (`profile::hioctane::gameport_timing`). They return what the
//! hardware would have returned: the loop count for an axis and the button bits, for a joystick whose position comes
//! from the host's controller.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

/// Full deflection in the game's units.
pub const FULL: i32 = 1023;

/// Joystick state shared with the host's input thread.
pub struct GamePort {
    axes: [AtomicI32; 4],
    buttons: AtomicU32,
    connected: AtomicBool,
}

pub static GAMEPORT: GamePort = GamePort {
    axes: [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)],
    buttons: AtomicU32::new(0),
    connected: AtomicBool::new(false),
};

impl GamePort {
    /// `axes` in game units (-1023..1023, 0 = centered); `buttons` bit n = button n+1 pressed.
    pub fn set(&self, axes: [i32; 4], buttons: u32, connected: bool) {
        for (a, v) in self.axes.iter().zip(axes) {
            a.store(v.clamp(-FULL, FULL), Ordering::Relaxed);
        }
        self.buttons.store(buttons & 0xf, Ordering::Relaxed);
        self.connected.store(connected, Ordering::Relaxed);
    }

    /// Axis `axis` in game units (-1023..1023), 0 while no controller is connected.
    pub fn axis(&self, axis: usize) -> i32 {
        if self.connected.load(Ordering::Relaxed) { self.axes[axis].load(Ordering::Relaxed) } else { 0 }
    }

    /// Buttons held (bit n = button n+1).
    pub fn pressed(&self) -> u32 {
        self.buttons()
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    fn buttons(&self) -> u32 {
        if self.connected.load(Ordering::Relaxed) { self.buttons.load(Ordering::Relaxed) } else { 0 }
    }
}
