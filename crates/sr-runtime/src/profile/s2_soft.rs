//! Screamer 2's software programs (`STARTL.EXE` low resolution, `STARTH.EXE` high resolution): the
//! game draws its own pixels into VGA / VESA memory (`crate::vga`), so none of the 3dfx program's
//! Glide, renderer or frame knowledge applies (its game code was compiled differently: only 30 % of it
//! matches). What does match byte for byte is the library code: the Watcom C start-up, the HMI timer
//! and sound libraries and the joystick routine. Those are hooked as in Rally's profile, at Rally's link
//! addresses translated through an address map made for each program (`s2_soft_map.rs`).

use crate::Machine;

#[path = "s2_soft_map.rs"]
mod map;
#[path = "s2_soft_sites.rs"]
mod sites;

pub fn install_cd_startl(m: &mut Machine) -> Result<(), String> {
    install(m, map::S2_CD_STARTL_MAP, sites::S2_CD_STARTL_SITES)
}

pub fn install_cd_starth(m: &mut Machine) -> Result<(), String> {
    install(m, map::S2_CD_STARTH_MAP, sites::S2_CD_STARTH_SITES)
}

pub fn install_gog_startl(m: &mut Machine) -> Result<(), String> {
    install(m, map::S2_GOG_STARTL_MAP, sites::S2_GOG_STARTL_SITES)
}

pub fn install_gog_starth(m: &mut Machine) -> Result<(), String> {
    install(m, map::S2_GOG_STARTH_MAP, sites::S2_GOG_STARTH_SITES)
}

fn install(m: &mut Machine, map: &'static [(u32, u32, i32)], segment_sites: &[(u32, &[u8])]) -> Result<(), String> {
    m.img.xlat = Some(map);
    m.core_only = true;
    crate::interp::set_enabled(false);
    crate::info!("Screamer 2 software program: library hooks through an address map of {} ranges", map.len());
    super::strt3fx::install_library(m)?;
    if let Err(e) = crate::vga::init(m) {
        crate::warn!("{e}");
    }
    install_tick_wait(m)?;
    // fs:/gs: table accesses (engine clippers, the translucent span drawer's blend table): made to trap,
    // then translated by segjit (`s2_soft_sites.rs`; the program's own link addresses)
    let map = m.img.xlat.take();
    let mut r = Ok(());
    for (link, bytes) in segment_sites {
        r = r.and(m.patch_segment_site(*link, bytes));
    }
    m.img.xlat = map;
    r?;
    crate::info!("segment emulation: {} sites patched", m.seg_sites.len());
    crate::segjit::SegJit::init(m, &[]);
    Ok(())
}

/// The game's tick wait, found by its bytes (Rally's at 504dc is the same routine):
///     push eax / mov eax, [ticks] / cmp eax, N / jl (back to the mov) / pop eax / ret
/// The frame loop's one wait: the finished frame is shown here (`vga::frame`). With the cooperative timer
/// (the Deck) the guest's timer interrupts are delivered here, the ticks it waits for at the pace of the
/// wall clock; the run time limit ends here too.
static TICK_WAIT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

fn install_tick_wait(m: &mut Machine) -> Result<(), String> {
    let mut hits = Vec::new();
    for o in m.img.objects.iter().filter(|o| o.code) {
        let code = unsafe { crate::mem::slice(o.addr, o.size) };
        for (i, w) in code.windows(13).enumerate() {
            if w[0] == 0x50 && w[1] == 0xa1 && w[6] == 0x83 && w[7] == 0xf8 && w[9..] == [0x7c, 0xf6, 0x58, 0xc3] {
                hits.push(o.addr + i as u32);
            }
        }
    }
    let [site] = hits[..] else {
        return Err(format!("tick wait: {} candidates, expected one", hits.len()));
    };
    let counter = unsafe { crate::mem::rd32(site + 2) };
    let _ = TICK_WAIT.set((counter, site + 8));
    // the program's own link address: the map is for Rally's
    let map = m.img.xlat.take();
    let link = m.img.to_link(site).ok_or("tick wait outside the image")?;
    let r = m.install_observer("tick wait (cooperative timer, run time limit)", link, tick_wait);
    m.img.xlat = map;
    crate::info!("tick wait at link {link:#x}: ticks at {}, waits for {}", m.where_(counter), unsafe { crate::mem::rd8(site + 8) });
    r
}

fn tick_wait(m: &mut Machine, _f: &mut crate::cpu::HookFrame, tramp: u32) -> crate::hooks::HookResult {
    let &(counter, target) = TICK_WAIT.get().unwrap();
    if crate::time::deterministic() || crate::time::cooperative_timer() {
        if let Some(s) = m.sched.as_ref() {
            let target = unsafe { crate::mem::rd8(target) } as i32;
            let before = crate::time::virtual_ticks();
            s.virtual_ticks_until(|| unsafe { crate::mem::rd32(counter) } as i32 >= target, 1000);
            if crate::time::cooperative_timer() {
                let elapsed = crate::time::virtual_ticks() - before;
                if elapsed > 0 && elapsed < 1000 {
                    crate::time::pace_guest_ticks(elapsed);
                }
            }
        }
    }
    crate::vga::frame();
    crate::stop_point(m);
    crate::hooks::HookResult::Resume(tramp)
}
