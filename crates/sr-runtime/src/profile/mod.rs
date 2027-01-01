//! Knowledge about specific original executables.
//!
//! A profile is selected by the SHA-256 of the executable and installs the hooks that
//! replace hardware-facing library code. Every hook re-checks the original bytes at its
//! address before patching, so a wrong profile can never patch the wrong code.

pub mod hioctane;
mod hioctane_intro;
pub mod hioctane_hud;
pub mod hioctane_scene;
mod hioctane_sprites;
mod hioctane_survey;

use crate::Machine;

pub struct Profile {
    pub name: &'static str,
    pub sha256: &'static str,
    pub install: fn(&mut Machine) -> Result<(), String>,
}

pub static PROFILES: &[Profile] = &[
    Profile {
        // Hi-Octane (Bullfrog, 1995), the Revised Edition's program (EXEC\HIOCTANE.EXE, 23 Oct 1995), unpatched;
        // software-drawn, Miles AIL 3 sound
        name: "Hi-Octane, Revised Edition (HIOCTANE.EXE)",
        sha256: "caf73b8023b677b1f89103a907e8386c459ee4d83899ef8d1bec040066a1ce5c",
        install: hioctane::install,
    },
];

pub fn find(sha256: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.sha256 == sha256)
}
