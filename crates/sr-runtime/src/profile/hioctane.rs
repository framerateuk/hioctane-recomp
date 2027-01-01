//! Hi-Octane (Bullfrog, 1995): the Revised Edition's `HIOCTANE.EXE` (23 Oct 1995, 736,605 bytes). A Watcom
//! DOS/4GW program, software-drawn (`crate::vga`: mode 13h and VESA 101h, banked), with Bullfrog's own engine and the
//! Miles AIL 3 sound library:
//! * Watcom start-up: the DOS/4GW part of it done here (`cstart_dos4g`);
//! * the clock: the game counts 120 Hz ticks either through a Miles timer (with a sound card) or its own
//!   int 8 handler at PIT divisor 26AFh; both run the same counter code. Its start and stop are replaced:
//!   the tick function `4e470` (a plain near function) goes to the scheduler, and no timer interrupt or Miles
//!   is involved. The counters only feed a debug readout (`[%d][120]`);
//! * the picture: shown at the end of the back buffer's copy to the screen (320x200 `5c548`; 640x480 `5d8cc`,
//!   five 64 KB banks), and at the retrace wait (`5c4e4`: the palette fades and some menus);
//! * the keyboard: the game's own int 9 handler (`4e660`), delivered by the scheduler;
//! * sound: Miles AIL's functions replaced (`crate::miles`): samples on the mixer, the XMIDI music through the
//!   game's FM driver in an interpreter. The launcher removes `C:\HIOCTANE.CD\SOUND\DIG.INI` and `MDI.INI` so
//!   the game looks for its drivers as on DOS (`SR_MILES=0`: silent, both INIs say `None`);
//! * the intro film (`exec\intro.exe`, run through `system()`): played natively (`hioctane_intro`).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;

/// Watcom's start-up, its DOS/4GW branch (extender detection, the PSP, environment and command line), from its first
/// bytes (`mov dx, 78h / mov ax, 0FF00h / int 21h`) to where it goes on.
const CSTART: u32 = 0x65d4a;
const CSTART_BYTES: &[u8] = &[0x66, 0xba, 0x78, 0x00, 0x66, 0xb8, 0x00, 0xff, 0xcd, 0x21];
const CSTART_RESUME: u32 = 0x65e35;
/// What it sets: the extender's flags (two bytes), the code selector, the environment (a far pointer), the PSP's
/// selector; the end of the program's data, where the command line goes.
const EXTENDER: u32 = 0xb7e96;
const CODE_SEL: u32 = 0x65c88;
const ENVIRONMENT: u32 = 0xb7e99;
const PSP: u32 = 0xb7e74;
const IMAGE_END: u32 = 0x16b904;

/// The clock's state: 0 stopped, 1 own int 8 handler, 2 Miles timer (handle in `TIMER_HANDLE`).
const CLOCK_MODE: u32 = 0xdad7d;
const TIMER_HANDLE: u32 = 0xdad79;
/// The tick function (`inc [dad65] / inc [dad69]`), near, ends in `ret`.
const TICK: u32 = 0x4e470;
const TICK_HZ: u32 = 120;
/// Game turns (pictures) a second: see `pace`.
const FRAME_HZ: f64 = 22.0;
/// The menus' pictures a second (not the game speed: on DOS they ran as fast as the PC drew them; tested 21 Dec
/// 2026: at 22 "the menu is still slow, I checked DOSBox and it's quite fast"; at 60 "a little too fast, it's hard
/// to go up just one option with the dpad": the menus move while an arrow is held).
const MENU_HZ: f64 = 40.0;
/// The world pass (`26b40`): a race picture (paced to the game speed); pictures without it are menus.
const WORLD_PASS: u32 = 0x26b40;
static WORLD_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The last picture was a race's (a world drawn for it); else a menu (or a race's pause).
static IN_RACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A race is on screen (the controller's buttons are the craft's; in the menus they are keys only).
pub fn in_race() -> bool {
    IN_RACE.load(std::sync::atomic::Ordering::Relaxed)
}

/// In the race loop's step that carries out the players' commands (`35210`), after it has added its own (a finished
/// race ends by command 3; in the game's own pause Esc, command 3 too, becomes "go on").
const COMMANDS: u32 = 0x35350;
/// Flags of the race (the byte `B92F5h`): 2 = a demonstration, which any key ends.
const RACE_FLAGS: u32 = 0xb92f5;
const DEMONSTRATION: u8 = 2;
/// The race's data and the local player's number; a player's own flags there (958h bytes a player; 10h = the game's
/// own pause, P, whose page Esc closes).
const RACE: u32 = 0xb92f8;
const PLAYER: u32 = 0xbbc8e;
const PLAYER_FLAGS: u32 = 0x226fa;
const OWN_PAUSE: u8 = 0x10;
/// A race being played: the pause menu opens over it.
static CAN_PAUSE: AtomicBool = AtomicBool::new(false);

/// A race is being played (no demonstration, and not in the game's own pause): Menu and Esc open the pause menu, where
/// the game itself leaves the race at once.
pub fn can_pause() -> bool {
    CAN_PAUSE.load(Relaxed)
}

/// `can_pause` for the picture about to be shown.
fn played(m: &Machine) -> bool {
    use crate::mem::{rd8, rd32};
    let at = |a: u32| m.img.link(a);
    unsafe {
        let (race, player) = (rd32(at(RACE)), rd32(at(PLAYER)));
        in_race() && race != 0 && player < 8 && rd8(at(RACE_FLAGS)) & DEMONSTRATION == 0 && rd8(race + PLAYER_FLAGS + 0x958 * player) & OWN_PAUSE == 0
    }
}

/// The players' commands (`36580`, six bytes a player at `[B92F8h] + 27AFCh`: a flag, the command, its argument): 3 =
/// leave the race (Esc), 4 = leave the race and the game (right Shift + Q).
const COMMAND: u32 = 0x27afd;
const LEAVE_RACE: u8 = 3;
const LEAVE_GAME: u8 = 4;
static LEAVE: AtomicU8 = AtomicU8::new(0);

/// "Quit race" and "Quit game" of the pause menu: out of the race into the game's menus, or out of the game, by the
/// game's own command, at its next step.
pub fn leave(game: bool) {
    LEAVE.store(if game { LEAVE_GAME } else { LEAVE_RACE }, Relaxed);
}

/// Before the commands are carried out: the one of the pause menu in the player's place, over whatever the keys gave.
fn commands(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let leave = LEAVE.swap(0, Relaxed);
    if leave != 0 {
        unsafe {
            let (race, player) = (crate::mem::rd32(m.img.link(RACE)), crate::mem::rd32(m.img.link(PLAYER)));
            crate::mem::wr8(race + COMMAND + 6 * player, leave);
        }
        crate::info!("pause menu: {}", if leave == LEAVE_GAME { "out of the game" } else { "out of the race" });
    }
    HookResult::Resume(tramp)
}

/// Controller buttons still held when the game goes on after `hold`: they chose or closed something in our menus, and
/// the game does not see them until they are let go (A is the booster, B a missile).
static MUTED: AtomicU32 = AtomicU32::new(0);

/// The buttons the game sees of those `held`, and what stays muted.
fn heard(held: u32, muted: u32) -> (u32, u32) {
    (held & !muted, held & muted)
}

/// While the settings or the pause menu are open the game stands still at the frame just shown: no ticks, no sound, the
/// same moment shown again. Its clocks go on where they stopped. The time it stood.
pub(super) fn hold(m: &Machine) -> Duration {
    let open = || crate::events::MENU_OPEN.load(Relaxed);
    if !open() {
        return Duration::ZERO;
    }
    let start = Instant::now();
    crate::info!("game paused (settings, pause menu)");
    crate::events::PAUSED.store(true, Relaxed);
    if let Some(a) = &m.audio {
        a.set_paused(true);
    }
    while open() {
        let t = Instant::now();
        crate::vga::frame_again();
        crate::stop_point(m);
        // (the display does not wait with VSync off)
        std::thread::sleep(Duration::from_millis(8).saturating_sub(t.elapsed()));
    }
    MUTED.store(crate::joystick::GAMEPORT.pressed(), Relaxed);
    if let Some(a) = &m.audio {
        a.set_paused(false);
    }
    crate::events::PAUSED.store(false, Relaxed);
    let held = start.elapsed();
    if let Some(s) = m.sched.as_ref() {
        s.skip_time(held);
    }
    crate::time::add_held(held);
    NEXT.with(|n| n.set(n.get().map(|t| t + held)));
    super::hioctane_scene::skip_time(held);
    crate::info!("game resumed after {:.1} s", held.as_secs_f32());
    held
}

pub fn install(m: &mut Machine) -> Result<(), String> {
    // the controller's "next view" (Y)
    crate::camera::install(m);
    m.install_hook("cstart: DOS/4GW environment setup", CSTART, CSTART_BYTES, cstart_dos4g)?;

    // The game's clock runs at 120 Hz (its tick function counts race time, AI, physics): the scheduler's base
    // rate is that.
    if let Some(s) = m.sched.as_mut() {
        s.base_hz = TICK_HZ as f64;
    }
    // the clock: start (`push ebx / push edi / push ebp / mov edx, [dad7d]`) and stop (`push ebx / mov eax, [dad7d]`),
    // the address as loaded (the image is relocated)
    let mode = m.img.link(CLOCK_MODE).to_le_bytes();
    let start: Vec<u8> = [0x53, 0x57, 0x55, 0x8b, 0x15].into_iter().chain(mode).collect();
    let stop: Vec<u8> = [0x53, 0xa1].into_iter().chain(mode).collect();
    m.install_hook("clock start (tick function on the scheduler)", 0x4e510, &start, clock_start)?;
    m.install_hook("clock stop", 0x4e5f0, &stop, clock_stop)?;

    // Watcom's `system()`, called only to run `exec\intro.exe` (the intro film, a program of its own; `-s` without
    // sound): played natively instead (`hioctane_intro`). There are no child programs here (the spawn path probes
    // DOS memory with int 21h 48h for a selector). `push ebx / push ebp / mov ebp, esp / sub esp, 8`
    m.install_hook("system() (the intro program)", 0x65016, &[0x53, 0x55, 0x89, 0xe5, 0x83, 0xec, 0x08], system)?;

    // Bullfrog's memory manager takes all memory at start-up: malloc(16 MB) until it fails, then 4 KB less per try
    // down to 4 KB (thousands of tries). Each one that Watcom's heap cannot serve asks DPMI for a block (int 31h
    // 0501h, a trap here). A request beyond what is left is answered at the `int 31h`'s set-up, without the trap:
    // the failure exit (eax = 0), past the fallback to DOS memory for blocks up to 64 KB (int 21h 48h selectors
    // loaded into ES, not possible natively).
    // It takes all it is offered: 64 MB (made for 8 MB machines; 256 MB of 16 MB blocks crashed Wine's WOW64 now
    // and then, an exception in int 31h refused as "not in stack limits").
    crate::services::dpmi::set_budget_mb(64);
    m.install_observer("Watcom heap: DPMI block request", 0x72682, dpmi_block_request)?;
    // Before taking it all, the memory manager sets 64 KB of DOS memory aside and gives it back at the end
    // (`2bd2a`): on DOS/4GW the C library's heap grows into it afterwards (fopen's malloc(8), Miles, the INI
    // reader), through the DOS-memory fallback above. Here the budget gets that much (and more) instead.
    m.install_observer("memory manager: reserve given back", 0x2bd1e, reserve_given_back)?;

    // Start in 640x480 (as the DOSBox package, `games/dos/Hi Octane/patch_exe.py`): the main init sets the screen
    // mode word and the player's copy of it to 1 (320x200) on every start; 8 = 640x480 with the high-res resources.
    // `SR_LOWRES=1` keeps 320x200.
    if std::env::var("SR_LOWRES").as_deref() != Ok("1") {
        let mode = m.img.link(0x16a73c).to_le_bytes();
        let set = |v: u8| -> Vec<u8> { [0x66, 0xc7, 0x05].into_iter().chain(mode).chain([v, 0]).collect() };
        m.patch("start-up screen mode 640x480", 0x29c68, &set(1), &set(8))?;
    }
    // ... and the player's copy, `mov word [edx+eax+22710h], 1` with edx = the level (`[b92f8]`, eax = 958h x the
    // player): on the first start there is no level yet (it is allocated further on, `29e36`), so DOS wrote the word
    // into conventional memory at 22710h + 958h x player. Under Wine the bottom megabyte is mapped and the stray
    // write went unseen; on Windows it is not, and the game crashed at start-up (tested 21 Dec 2026). The write is
    // done here only when there is a level, then the game goes on after the instruction.
    let player_mode = if std::env::var("SR_LOWRES").as_deref() == Ok("1") { 1 } else { 8 };
    m.install_hook_arg(
        "start-up screen mode (player's copy, only with a level)",
        0x29c79,
        &[0x66, 0xc7, 0x84, 0x02, 0x10, 0x27, 0x02, 0x00, 0x01, 0x00],
        player_screen_mode,
        player_mode,
    )?;

    if let Err(e) = crate::vga::init(m) {
        crate::warn!("{e}");
    }
    // the retrace wait: `push dx / mov dx, 3dah / in al, dx / test al, 8 / je (back to in) / pop dx / ret`
    const RETRACE: &[u8] = &[0x66, 0x52, 0x66, 0xba, 0xda, 0x03, 0xec, 0xa8, 0x08, 0x74, 0xfb, 0x66, 0x5a, 0xc3];
    m.install_hook("VGA retrace wait", 0x5c4e4, RETRACE, retrace_wait)?;
    // the end of the back buffer's copy to the screen: 320x200 (`5c548`, mode 13h) and 640x480 (`5d8cc`, after
    // the fifth bank), both at `cmp byte [b6a96], 0` before the pointer is drawn again. (`5d8cc`'s 640x400 path,
    // VESA 100h, ends in `call` + `ret` with no place for an observer; the game's modes are 1 and 8.)
    m.install_observer("screen copy done (320x200)", 0x5c56e, present)?;
    m.install_observer("screen copy done (640x480)", 0x5d95c, present)?;
    m.install_observer("the world pass (a race picture: the game speed)", WORLD_PASS, world_pass)?;
    m.install_observer("the players' commands (the pause menu's)", COMMANDS, commands)?;

    // diagnostics: `SR_OBSERVE="link,link,..."` logs registers and stack at those addresses
    if let Ok(list) = std::env::var("SR_OBSERVE") {
        for a in list.split(',').filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok()) {
            if let Err(e) = m.install_observer("observer", a, crate::observe_generic) {
                crate::warn!("{e}");
            }
        }
    }

    if std::env::var("SR_MILES").as_deref() != Ok("0") {
        crate::miles::install(m)?;
    }

    // The palette (`5c500`: mask, then 768 bytes to 3c9h one port write at a time, a trap each): all at once.
    // `push ebx / push ebp / mov ebp, esp / mov al, 0ffh`
    m.install_hook("palette set", 0x5c500, &[0x53, 0x55, 0x89, 0xe5, 0xb0, 0xff], palette_set)?;
    // The joystick (`29130`): its three ways of timing the gameport's axes (2, 3 or 4 axes) count reads of port
    // 201h until each axis bit drops, a trap each, up to 10,000 (no stick). Each loop is replaced, at
    // `mov ecx, 2710h / cli`, by its result: the counts of the controller's position (the virtual gameport), or the
    // timeout at once with no controller (the keyboard drives). Resumed at its `sti`.
    for (at, done) in [(0x291bd, 0x291e3), (0x29204, 0x29234), (0x29251, 0x2928b)] {
        m.install_hook_arg("joystick: gameport timing", at, &[0xb9, 0x10, 0x27, 0x00, 0x00, 0xfa], gameport_timing, done)?;
    }
    // stage 4: the world through the native renderer (`SR_HIO_NATIVE=0`: without)
    super::hioctane_scene::install(m)?;
    super::hioctane_sprites::install(m)?;
    crate::segjit::SegJit::init(m);
    Ok(())
}

fn cstart_dos4g(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    use crate::mem::{FLAT_DS, slice_mut, wr8, wr16, wr32};
    let l = |a: u32| m.img.link(a);
    let dest = (l(IMAGE_END) + 15) & !15;
    // empty command tail: "\0", then the program name over the second terminator
    let name = m.program.as_bytes();
    unsafe {
        wr8(l(EXTENDER), 1);
        wr8(l(EXTENDER + 1), 0);
        wr16(l(CODE_SEL), FLAT_DS);
        wr32(l(ENVIRONMENT), m.env_linear);
        wr16(l(ENVIRONMENT + 4), FLAT_DS);
        wr16(l(PSP), m.dos.psp_sel);
        wr8(dest, 0);
        slice_mut(dest + 1, name.len() as u32).copy_from_slice(name);
        wr8(dest + 1 + name.len() as u32, 0);
    }
    f.esi = dest + 1;
    f.edi = dest + 1 + name.len() as u32 + 1;
    f.ebp = 0;
    crate::debug!("cstart: command line at {dest:#x}, program '{}'", m.program);
    HookResult::Resume(l(CSTART_RESUME))
}

/// The clock's start: the tick function at 120 Hz on the scheduler, recorded as the Miles timer mode (2) so the
/// game's own stop path and checks see a running clock. Returns 1, as the original.
fn clock_start(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let mode = m.img.link(CLOCK_MODE);
    if unsafe { crate::mem::rd32(mode) } == 0 {
        let tick = m.img.link(TICK);
        let handle = m.sched.as_ref().map_or(0, |s| s.register(TICK_HZ, tick));
        unsafe {
            crate::mem::wr32(m.img.link(TIMER_HANDLE), handle);
            crate::mem::wr32(mode, 2);
        }
        crate::info!("clock: tick function {} at {TICK_HZ} Hz on the scheduler (handle {handle})", m.where_(tick));
    }
    f.eax = 1;
    HookResult::Return(0)
}

/// The clock's stop: the scheduler's event removed. Returns 1, as the original.
fn clock_stop(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let mode = m.img.link(CLOCK_MODE);
    if unsafe { crate::mem::rd32(mode) } != 0 {
        let handle = unsafe { crate::mem::rd32(m.img.link(TIMER_HANDLE)) };
        if let Some(s) = m.sched.as_ref() {
            s.remove(handle);
        }
        unsafe { crate::mem::wr32(mode, 0) };
        crate::info!("clock: stopped");
    }
    f.eax = 1;
    HookResult::Return(0)
}

/// In place of `mov word [edx+eax+22710h], mode` (`29c79`, 10 bytes): the write only when the level exists (edx).
fn player_screen_mode(m: &mut Machine, f: &mut HookFrame, mode: u32) -> HookResult {
    if f.edx != 0 {
        unsafe { crate::mem::wr16(f.edx.wrapping_add(f.eax).wrapping_add(0x22710), mode as u16) };
    }
    HookResult::Resume(m.img.link(0x29c83))
}

/// Before `mov ecx, [esp+10h] / mov ebx, eax / mov ax, 0501h / int 31h` in Watcom's heap growth (`72673`, the size
/// at `[esp+10h]`): a size beyond the DPMI budget goes straight to the failure exit (`7273f`: eax = 0).
fn dpmi_block_request(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let size = f.stack(4);
    if size > m.dpmi.free_bytes() {
        f.eax = 0;
        return HookResult::Resume(m.img.link(0x7273f));
    }
    HookResult::Resume(tramp)
}

/// Before the 64 KB DOS reserve is freed (`call 65b84`), at `mov eax, [esp] / shr eax, 10h`.
fn reserve_given_back(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    const HEAP_AFTER_GRAB: u32 = 1024 * 1024;
    m.dpmi.grant(HEAP_AFTER_GRAB);
    crate::debug!("memory manager: all memory taken; {HEAP_AFTER_GRAB:#x} bytes more for the C library's heap");
    HookResult::Resume(tramp)
}

/// `palette_set(rgb)`: 256 entries of 6-bit red, green, blue.
fn palette_set(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let rgb = f.stack(1);
    m.io_write(0x3c6, 1, 0xff);
    m.io_write(0x3c8, 1, 0);
    for i in 0..0x300 {
        m.io_write(0x3c9, 1, unsafe { crate::mem::rd8(rgb + i) } as u32);
    }
    HookResult::Return(0)
}

/// The count of an axis at rest. The game calibrates from its first reading, taken as the rest position: the
/// range is a sixth of it to one and a half times it (`295f8`).
const STICK_REST: i32 = 1000;

/// A count for `v` (-1023..1023, the virtual gameport's units): a little past the game's calibrated ends at full
/// deflection.
fn stick_count(v: i32) -> u32 {
    let f = v.clamp(-1023, 1023) as f32 / 1023.0 * 1.05;
    let span = if f < 0.0 { (STICK_REST - STICK_REST / 6) as f32 } else { (STICK_REST / 2) as f32 };
    (STICK_REST as f32 + f * span).round().max(1.0) as u32
}

/// A gameport timing loop (counts at `[ebp-18h]` X, `[ebp-14h]` Y, `[ebp-10h]` / `[ebp-0ch]` the other two; al the
/// last port read, ecx what is left of the 10,000): X = steering, Y = the triggers (left - right: forward is up),
/// the other axes at rest, the buttons (active low in the high nibble). No controller: the timeout (ecx = 0).
fn gameport_timing(m: &mut Machine, f: &mut HookFrame, done: u32) -> HookResult {
    use crate::joystick::GAMEPORT;
    if !GAMEPORT.is_connected() {
        f.ecx = 0;
        f.eax = 0xff;
        return HookResult::Resume(m.img.link(done));
    }
    let x = stick_count(GAMEPORT.axis(0));
    let y = stick_count(GAMEPORT.axis(3) - GAMEPORT.axis(1));
    let rest = STICK_REST as u32;
    unsafe {
        crate::mem::wr32(f.ebp.wrapping_sub(0x18), x);
        crate::mem::wr32(f.ebp.wrapping_sub(0x14), y);
        crate::mem::wr32(f.ebp.wrapping_sub(0x10), rest);
        crate::mem::wr32(f.ebp.wrapping_sub(0x0c), rest);
    }
    // the menus confirm with button 1 (the minigun, X) as with Enter: there the buttons are not shown to the game,
    // the controller's keys drive the menus (A = Enter, Menu = Esc; tested 21 Dec 2026)
    let (buttons, muted) = heard(GAMEPORT.pressed(), MUTED.load(Relaxed));
    MUTED.store(muted, Relaxed);
    let buttons = if in_race() { buttons } else { 0 };
    f.eax = (!buttons & 0xf) << 4;
    f.ecx = 10_000 - x.max(y).max(rest).min(9_999);
    HookResult::Resume(m.img.link(done))
}

/// `system(command)`: the intro program played natively (0, its exit code); anything else, or no film: -1, the
/// command could not be run.
fn system(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let command = String::from_utf8_lossy(&unsafe { crate::mem::cstr(f.stack(1), 128) }).to_string();
    let program = command.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    f.eax = if program.ends_with("intro.exe") && super::hioctane_intro::play(m, &command) {
        0
    } else {
        crate::info!("system(\"{command}\"): not run (no child programs)");
        u32::MAX
    };
    HookResult::Return(0)
}

thread_local! {
    /// When the last step was due (`pace`).
    static NEXT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// When `present` last showed a picture; the next retrace of a 70 Hz screen.
    static SHOWN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static RETRACE_AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The retrace wait: the next retrace of a 70 Hz screen, with the picture as it is (the palette fades, some menus). A
/// screen that is copied from the back buffer is shown and paced there (`present`).
fn retrace_wait(m: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    let now = Instant::now();
    if SHOWN.with(|t| t.get()).is_some_and(|t| now.duration_since(t) < Duration::from_millis(60)) {
        return HookResult::Return(0);
    }
    let base = RETRACE_AT.with(|t| t.get()).filter(|d| now.saturating_duration_since(*d) < Duration::from_millis(100)).unwrap_or(now);
    let due = base + Duration::from_secs_f64(1.0 / 70.0);
    RETRACE_AT.with(|t| t.set(Some(due)));
    sleep_until(due);
    if crate::time::cooperative_timer() {
        if let Some(s) = m.sched.as_ref() {
            s.cooperative_frame();
        }
    }
    crate::vga::RETRACE_FRAMES.fetch_add(1, Relaxed);
    crate::vga::frame();
    crate::stop_point(m);
    hold(m);
    HookResult::Return(0)
}

/// The game speed: race steps (pictures) per second, the player's setting (0 = the default).
static GAME_HZ: AtomicU32 = AtomicU32::new(0);

pub fn set_game_hz(steps_per_second: u32) {
    GAME_HZ.store(steps_per_second, Relaxed);
}

pub fn game_hz() -> u32 {
    GAME_HZ.load(Relaxed)
}

/// The game's own speed: one game turn per picture, nothing waits for a clock (the race counter goes up once per
/// frame; DOSBox at twice the cycles races twice as fast). the DOSBox Pure (77,000 cycles x 1.6) gives about
/// 31 turns a second on the starting grid, slower on busy tracks: it ran as fast as the PC allowed. The pictures are
/// paced to the player's game speed (`game_hz`, the settings' Gameplay tab, 15..30), 22 a second by default
/// (a player, 21 Dec 2026: "22 felt much more like the game felt"; at 30 the busy tracks race too fast). The menus (no
/// world drawn for the picture) at `MENU_HZ`. `SR_FRAME_HZ` overrides all of it (tests; 0 = unpaced).
/// The step's due time and the time between steps (None: unpaced); not waited for.
fn pace() -> Option<(Instant, Duration)> {
    static FORCED: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    let race = WORLD_DRAWN.swap(false, std::sync::atomic::Ordering::Relaxed);
    IN_RACE.store(race, std::sync::atomic::Ordering::Relaxed);
    let hz = FORCED.get_or_init(|| std::env::var("SR_FRAME_HZ").ok().and_then(|v| v.parse().ok())).unwrap_or_else(|| match game_hz() {
        _ if !race => MENU_HZ,
        0 => FRAME_HZ,
        n => n as f64,
    });
    if hz <= 0.0 {
        return None;
    }
    NEXT.with(|next| {
        let now = Instant::now();
        // behind by more than a few frames (loading, a pause): start again from now
        let base = next.get().filter(|d| now.saturating_duration_since(*d) < Duration::from_millis(100)).unwrap_or(now);
        let period = Duration::from_secs_f64(1.0 / hz);
        let deadline = base + period;
        next.set(Some(deadline));
        Some((deadline, period))
    })
}

fn world_pass(_: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    WORLD_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
    HookResult::Resume(tramp)
}

fn sleep_until(t: Instant) {
    let now = Instant::now();
    if t > now {
        std::thread::sleep(t - now);
    }
}

/// A finished picture is in the VESA window: shown, and the cooperative timer served (the frame's ticks and
/// keys).
fn present(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    thread_local! {
        /// When the last picture went back to the game; the game's work per step, averaged (60 fps).
        static LEFT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
        static WORK: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::from_millis(8)) };
        /// (SMOOTHLOG) this step's work and how late the game went on after the last step's frames.
        static LAST_WORK: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) };
    }
    if let Some(l) = LEFT.with(|l| l.take()) {
        let took = l.elapsed();
        LAST_WORK.with(|c| c.set((took.as_secs_f64() * 1000.0, c.get().1)));
        if took < Duration::from_millis(100) {
            WORK.with(|w| w.set(w.get().mul_f64(0.9) + took.mul_f64(0.1)));
        }
    }
    let step = pace();
    let playing = played(m);
    CAN_PAUSE.store(playing, Relaxed);
    if !playing {
        // (chosen on a race's last picture: nothing to leave any more, and the next race must not end by it)
        LEAVE.store(0, Relaxed);
    }
    // 60 fps (the interpolated frame rate, a race under the native view): the picture at every display refresh
    // until the game must go on (its next step due, less its work), each frame of the view where it will be when
    // shown; else the picture once, at its step's time
    let smooth = crate::interp::enabled() && super::hioctane_scene::smooth_active();
    let resume = match step {
        Some((due, period)) if smooth => {
            // (the game goes on up to two refreshes before its step is due: never sooner)
            sleep_until(due - Duration::from_millis(40).min(period * 9 / 10));
            super::hioctane_scene::set_step_at(due);
            let now = Instant::now();
            let late = if now >= due { (now - due).as_secs_f64() } else { -(due - now).as_secs_f64() } * 1000.0;
            let (work, over) = LAST_WORK.with(|c| c.get());
            super::hioctane_scene::smooth_step(late, work, over);
            Some(due + period)
        }
        Some((due, _)) => {
            sleep_until(due);
            super::hioctane_scene::set_step_at(due);
            None
        }
        None => None,
    };
    super::hioctane_survey::frame(m);
    super::hioctane_scene::present(m);
    super::hioctane_sprites::frame();
    SHOWN.with(|t| t.set(Some(Instant::now())));
    if crate::time::cooperative_timer() {
        if let Some(s) = m.sched.as_ref() {
            s.cooperative_frame();
        }
    }
    match resume {
        Some(r) => {
            // the frames until the refresh by which the next step is due
            crate::vga::frame_until(Some(r));
            let over = Instant::now().saturating_duration_since(r).as_secs_f64() * 1000.0;
            LAST_WORK.with(|c| c.set((c.get().0, over)));
        }
        None => crate::vga::frame(),
    }
    crate::stop_point(m);
    hold(m);
    LEFT.with(|l| l.set(Some(Instant::now())));
    HookResult::Resume(tramp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_held_in_the_menu_are_not_heard() {
        // A (the booster) chose "Resume" and is still held: muted until it is let go
        assert_eq!(heard(0b100, 0b100), (0, 0b100));
        // a second button pressed meanwhile is heard at once
        assert_eq!(heard(0b101, 0b100), (0b001, 0b100));
        // let go: heard again from its next press on
        assert_eq!(heard(0, 0b100), (0, 0));
        assert_eq!(heard(0b100, 0), (0b100, 0));
    }
}
