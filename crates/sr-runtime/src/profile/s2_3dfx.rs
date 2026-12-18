//! Screamer 2's 3dfx program (`S2_3DFX.EXE`, the patch that loads `GLIDE2X.OVL`), run through Rally's
//! profile: the engine is largely Screamer Rally's, so every link address the runtime knows from
//! `STRT3FX.EXE` is translated to Screamer 2's through an address map made by comparing the two
//! programs (`s2_3dfx_map.rs`, from the Retrodeck repo's `games/windows/Screamer 2 Recomp/tools/addrmap.py`).
//! Hooks and patches whose bytes are not there in Screamer 2 are skipped with a warning.

use crate::Machine;

#[path = "s2_3dfx_map.rs"]
mod map;

pub fn install(m: &mut Machine) -> Result<(), String> {
    m.img.xlat = Some(map::S2_3DFX_MAP);
    m.lenient = true;
    // the game draws through its own Glide calls: Rally's renderer and data readers stay out
    m.core_only = true;
    crate::info!("Screamer 2: Rally's profile through an address map of {} ranges", map::S2_3DFX_MAP.len());
    super::strt3fx::install(m)
}
