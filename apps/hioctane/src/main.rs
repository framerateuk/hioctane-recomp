// No console window for players (the log is logs/runtime.log).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Hi-Octane for modern Windows: Hi-Octane Enhanced.
//!
//! ```text
//! HiOctaneEnhanced.exe [--folder HIOCTANE] [--data DIR] [--log debug|trace]
//! ```
//!
//! With no arguments: the game in `HIOCTANE\` beside the program, unpacked there from the player's CD image the first
//! time, with Bullfrog's revision put over it from the player's patch (`hio_patch`). `--data` is the folder that holds
//! the game's writable drive C: (settings, saved games); it defaults to `data` next to the executable.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use sr_runtime::log::{self, Level};

mod crt_menu;
mod display;
mod dosmem;
mod hio_patch;
mod keyscript;
mod launcher;
mod menu;
mod message;
mod settings;

use settings::Settings;

pub fn log_info(s: &str) {
    log::write(Level::Info, format_args!("{s}"));
}

/// What the program needs beside it.
const NEEDS: &str = "Hi-Octane Enhanced runs from your own copy of the game. Next to HiOctaneEnhanced.exe, put:\n\n\
    - your Hi-Octane CD as a CD image (.cue and .bin, or .iso), and\n\
    - Bullfrog's Revised Edition patch, hioctanepatch.zip (the program puts it in place the first time).\n\n\
    See the README for the details.";

struct Args {
    /// The game's folder.
    folder: Option<PathBuf>,
    data: PathBuf,
    /// The game's program in its folder (found by itself).
    exe: Option<String>,
    level: Level,
    seconds: Option<f64>,
    dump: Option<(PathBuf, u64)>,
    filter: Option<sr_render::Filter>,
    keys: Option<String>,
    pad: Option<String>,
    fullscreen: bool,
    aspect: Option<sr_render::Aspect>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let mut a = Args { folder: None, data: exe_dir.join("data"), exe: None, level: Level::Info, seconds: None, dump: None, filter: None, keys: None, pad: None, fullscreen: false, aspect: None };
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{k} needs a value"));
        match k.as_str() {
            "--folder" => a.folder = Some(val()?.into()),
            "--data" => a.data = val()?.into(),
            "--exe" => a.exe = Some(val()?),
            "--dump-frames" => {
                let v = val()?;
                let (dir, every) = v.split_once(',').map(|(d, n)| (d.to_string(), n.parse().unwrap_or(60))).unwrap_or((v, 60));
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                a.dump = Some((dir.into(), every));
            }
            "--filter" => {
                a.filter = Some(match val()?.as_str() {
                    "nearest" => sr_render::Filter::Nearest,
                    "bilinear" => sr_render::Filter::Bilinear,
                    f => return Err(format!("unknown filter {f}")),
                })
            }
            "--keys" => a.keys = Some(val()?),
            "--pad" => a.pad = Some(val()?),
            "--fullscreen" => a.fullscreen = true,
            "--aspect" => {
                let v = val()?;
                a.aspect = Some(sr_render::Aspect::parse(&v).ok_or_else(|| format!("unknown aspect {v} (auto, 16:9, 21:9, 32:9 or 4:3)"))?)
            }
            "--seconds" => a.seconds = Some(val()?.parse().map_err(|_| "--seconds needs a number")?),
            "--log" => {
                a.level = match val()?.as_str() {
                    "error" => Level::Error,
                    "warn" => Level::Warn,
                    "info" => Level::Info,
                    "debug" => Level::Debug,
                    "trace" => Level::Trace,
                    l => return Err(format!("unknown log level {l}")),
                }
            }
            _ => return Err(format!("unknown argument {k}")),
        }
    }
    Ok(a)
}

/// The game: the folder named, or `HIOCTANE\` beside the program, where the player's CD image is unpacked if the game is
/// not there yet, with Bullfrog's revision put over it from the player's patch if it is not revised yet
/// (`hio_patch`). Its folder, and its program in it.
fn find_game(exe_dir: &Path, a: &Args) -> Result<(PathBuf, String), String> {
    let game = a.folder.clone().unwrap_or_else(|| exe_dir.join("HIOCTANE"));
    if a.folder.is_none() && !is_hioctane(&game) {
        hio_patch::unpack_cd(exe_dir).map_err(|e| format!("The CD image could not be unpacked:\n\n{e}"))?;
    }
    let exe = a.exe.clone().or_else(|| hioctane_exe(&game).map(String::from)).filter(|_| is_hioctane(&game)).ok_or_else(|| format!("No game found.\n\n{NEEDS}"))?;
    hio_patch::apply(&game, &exe, exe_dir).map_err(|e| format!("Bullfrog's Revised Edition patch could not be put in place:\n\n{e}"))?;
    Ok((game, exe))
}

/// Hi-Octane (Bullfrog, 1995) in `game`: the CD's folders with the Revised Edition's files over them
/// (`MAPS\`, `DATA\TMAPS.DAT`, the program: `hioctane_exe`).
fn is_hioctane(game: &Path) -> bool {
    game.join("MAPS").is_dir() && game.join("DATA").join("TMAPS.DAT").is_file() && hioctane_exe(game).is_some()
}

/// Hi-Octane's program in `game`, relative to it: `HIOCTANE.EXE` (the Deck package), else `EXEC\HIOCTANE.EXE`
/// (where the CD and the Revised Edition's INSTALL.EXE put it). The game runs from `game` either way.
fn hioctane_exe(game: &Path) -> Option<&'static str> {
    ["HIOCTANE.EXE", "EXEC\\HIOCTANE.EXE"].into_iter().find(|e| game.join(e.replace('\\', "/")).is_file())
}

/// The game's sound folder on its drive C:. The runtime replaces Miles' functions (`sr_runtime::miles`): the settings
/// its SETSOUND program would write there (Miles' `DIG.INI` and `MDI.INI`) are left out, so the game tries its driver
/// files as on DOS with no setup run. `SR_MILES=0`: silent, the drivers `None` (every line ends in CRLF: Miles' reader
/// skips a last line without an end).
fn prepare_sound(c_root: &Path) -> Result<(), String> {
    let sound = c_root.join("HIOCTANE.CD").join("SOUND");
    std::fs::create_dir_all(&sound).map_err(|e| e.to_string())?;
    let silent = std::env::var("SR_MILES").as_deref() == Ok("0");
    for name in ["DIG.INI", "MDI.INI"] {
        if silent {
            std::fs::write(sound.join(name), b"DEVICE None\r\nDRIVER None\r\n").map_err(|e| format!("{name}: {e}"))?;
        } else if sound.join(name).exists() {
            std::fs::remove_file(sound.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(())
}

/// The controller's B and Menu (Start), codes of their own (no key has them): what they do depends on where the game is
/// (`game_scancode`, `key_event`).
const B_KEY: u8 = 0x7b;
const START_KEY: u8 = 0x7a;

/// The keys on the controller (its sticks, triggers, X / B / A and Y: `sr_input::PadSettings`): the weapons' too (Z / X / C, so they work whichever input the game listens to), A = Enter
/// as well (the menus' confirm: in the menus the game does not see the joystick's buttons, `hioctane::gameport_timing`;
/// the races do not use Enter), B = Esc in the menus (back), Menu = the pause menu in a race, else Esc, View = F12 (the
/// settings), the left stick's click = P (the game's own pause), the right stick = the views (up 1 cockpit, right 2
/// near, down 3 medium, left 4 far), LB / RB = Page Up / Down (the settings' tabs), the D-pad = the arrows.
fn pad_keys() -> Vec<(sr_input::Source, u8, bool)> {
    use sr_input::{Source, Stick};
    vec![
        (Source::Button(0x4000), 0x2c, false), // X: Z, minigun
        (Source::Button(0x2000), B_KEY, false),
        (Source::Button(0x1000), 0x2e, false), // A: C, booster
        (Source::Button(0x1000), 0x1c, false), // A: Enter
        (Source::Button(0x0040), 0x19, false),
        (Source::HalfAxis(Stick::RY, true), 0x02, false),
        (Source::HalfAxis(Stick::RX, true), 0x03, false),
        (Source::HalfAxis(Stick::RY, false), 0x04, false),
        (Source::HalfAxis(Stick::RX, false), 0x05, false),
        (Source::Button(0x0010), START_KEY, false),
        (Source::Button(0x0020), 0x58, false),
        (Source::Button(0x0100), 0x49, true),
        (Source::Button(0x0200), 0x51, true),
        (Source::Button(0x0001), 0x48, true),
        (Source::Button(0x0002), 0x50, true),
        (Source::Button(0x0004), 0x4b, true),
        (Source::Button(0x0008), 0x4d, true),
    ]
}

/// The game's scancode for a key: the controller's own codes as the key they stand for now (B: the missile's key in a
/// race, Esc in the menus; Menu: Esc), let go as they were pressed. None: nothing for the game.
fn game_scancode(sc: u8) -> Option<u8> {
    static HELD: [AtomicU8; 2] = [const { AtomicU8::new(0) }; 2];
    let Some(i) = [B_KEY, START_KEY].iter().position(|&k| k == sc & 0x7f) else { return Some(sc) };
    if sc & 0x80 != 0 {
        return Some(HELD[i].swap(0, Relaxed)).filter(|&k| k != 0).map(|k| k | 0x80);
    }
    let k = if i == 0 && sr_runtime::profile::hioctane::in_race() { 0x2d } else { 0x01 };
    HELD[i].store(k, Relaxed);
    Some(k)
}

/// A key for the game, from the window, a script or the controller.
fn to_game(sc: u8) {
    if sc & 0x7f == sr_input::NEXT_VIEW_KEY {
        // the next view: its key held for a few pictures (the game looks at its keys once in each)
        if let Some(k) = sr_runtime::camera::next_view_key().filter(|_| sc & 0x80 == 0) {
            sr_runtime::events::push_scancode(k);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(80));
                sr_runtime::events::push_scancode(k | 0x80);
            });
        }
    } else if let Some(sc) = game_scancode(sc) {
        sr_runtime::events::push_scancode(sc);
    }
}

/// The settings the game's own code follows (each has an item in the menu: `menu::apply`).
fn game_options(s: &Settings) {
    use sr_runtime::profile::{hioctane, hioctane_hud, hioctane_scene};
    hioctane::set_game_hz(s.game_speed);
    hioctane_scene::set_view_distance(s.view_distance);
    hioctane_hud::set_spread(s.hud_spread);
    // graphics.renderer (SR_NATIVE=1 / 0 overrides it; read at each race's start)
    hioctane_scene::set_requested(s.native_renderer);
}

/// The system allocator, noting a failed request (size, alignment, backtrace) in `alloc_fail.txt` before
/// Rust's out-of-memory abort, which in the Windows build prints nowhere.
struct NotingAlloc;

unsafe impl std::alloc::GlobalAlloc for NotingAlloc {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        let p = unsafe { std::alloc::System.alloc(l) };
        if p.is_null() {
            note_alloc_failure(l.size(), l.align());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        let p = unsafe { std::alloc::System.alloc_zeroed(l) };
        if p.is_null() {
            note_alloc_failure(l.size(), l.align());
        }
        p
    }
    unsafe fn realloc(&self, ptr: *mut u8, l: std::alloc::Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { std::alloc::System.realloc(ptr, l, new_size) };
        if p.is_null() {
            note_alloc_failure(new_size, l.align());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, l: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(ptr, l) }
    }
}

#[global_allocator]
static ALLOC: NotingAlloc = NotingAlloc;

fn note_alloc_failure(size: usize, align: usize) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let bt = std::backtrace::Backtrace::force_capture();
    let _ = std::fs::write("alloc_fail.txt", format!("allocation of {size} bytes (align {align}) failed\n{bt}\n"));
    BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
}

fn main() -> ExitCode {
    // The game's timing (the frame timer, the menus' waits, 60 fps) is built on the cooperative timer: without it a game
    // on this runtime crawled under Wine and crashed to the desktop on Windows. On always, not only by the Deck's
    // launch options (still overridable for tests). Set before any thread starts, and inherited by the
    // launcher's child process.
    if std::env::var_os("SR_COOPERATIVE_TIMER").is_none() {
        unsafe { std::env::set_var("SR_COOPERATIVE_TIMER", "1") };
    }
    if let Some(code) = launcher::run_as_launcher() {
        return code;
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            message::error(&e);
            return ExitCode::from(2);
        }
    };
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let logs = exe_dir.join("logs");
    log::init(&logs.join("runtime.log"), args.level);
    // VGA memory and DOS memory at their true addresses, in the program's image (dosmem.rs)
    dosmem::open();
    dosmem::trap_low();
    dosmem::report_low();
    // a panic aborts the process (no console in the Windows build): its message goes to the log first
    std::panic::set_hook(Box::new(|info| {
        log::write(Level::Error, format_args!("panic: {info}"));
        log::flush();
    }));
    let settings_path = args.data.join("settings.ini");
    let (settings, warnings) = Settings::load(&settings_path);
    for w in warnings {
        log::write(Level::Warn, format_args!("{}: {w}", settings_path.display()));
    }
    // the game beside the program, unpacked there from the CD image and revised the first time
    let (game, game_exe) = match find_game(&exe_dir, &args) {
        Ok(g) => g,
        Err(e) => {
            log::write(Level::Error, format_args!("{e}"));
            log::flush();
            message::error(&format!("Hi-Octane cannot start.\n\n{e}"));
            return ExitCode::FAILURE;
        }
    };
    log::write(Level::Info, format_args!("game folder: {} ({game_exe})", game.display()));
    let script = match args.pad.as_deref().map(sr_input::script::Script::parse).transpose() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("--pad: {e}");
            return ExitCode::from(2);
        }
    };
    let c_root = args.data.join("C");
    if let Err(e) = prepare_sound(&c_root) {
        log::write(Level::Error, format_args!("cannot prepare the game folder: {e}"));
        return ExitCode::FAILURE;
    }
    // a settings file from an older version lacks the newer options: write it again (with the values just read) so
    // that they appear in it
    let existing = std::fs::read_to_string(&settings_path).unwrap_or_default();
    let missing = settings.to_ini().lines().filter(|l| !l.starts_with(';') && l.contains(" = ")).any(|l| {
        let key = l.split(" = ").next().unwrap_or("").trim();
        !existing.lines().any(|e| e.split('=').next().is_some_and(|k| k.trim() == key) && e.contains('='))
    });
    if missing {
        if let Err(e) = std::fs::write(&settings_path, settings.to_ini()) {
            log::write(Level::Warn, format_args!("cannot save {}: {e}", settings_path.display()));
        }
    }
    // SR_HEADLESS=1 (diagnostics): no window, no Direct3D, no sound -- the game runs without a
    // renderer for --seconds, with scripted keys (--keys); for testing under Wine where no window may be opened
    if std::env::var_os("SR_HEADLESS").is_some() {
        if std::env::var_os("SR_DETERMINISTIC").is_some() {
            sr_runtime::time::set_deterministic(true);
        }
        game_options(&settings);
        if let Some(script) = &args.keys {
            if let Err(e) = keyscript::spawn(script, sr_runtime::events::push_scancode) {
                log::write(Level::Error, format_args!("--keys: {e}"));
                return ExitCode::from(2);
            }
        }
        // a scripted controller (--pad): the input thread, its keys straight to the guest
        let _input = script.clone().map(|script| {
            sr_input::start(
                sr_input::InputConfig { pad: Arc::new(Mutex::new(settings.pad.clone())), keys: pad_keys(), script: Some(script) },
                Box::new(|j, connected| sr_runtime::joystick::GAMEPORT.set(j.axes, j.buttons, connected)),
                // (no overlay here: the Menu button in a race is the pause menu's "Quit race", confirmed)
                Box::new(|sc| match sc {
                    START_KEY if sr_runtime::profile::hioctane::can_pause() => {
                        // (SR_HIO_HOLD=1: held for five seconds and on again instead)
                        if std::env::var_os("SR_HIO_HOLD").is_some() {
                            sr_runtime::events::MENU_OPEN.store(true, Relaxed);
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_secs(5));
                                sr_runtime::events::MENU_OPEN.store(false, Relaxed);
                            });
                        } else {
                            sr_runtime::profile::hioctane::leave(false);
                        }
                    }
                    _ => to_game(sc),
                }),
                Box::new(|msg| log::write(Level::Info, format_args!("input: {msg}"))),
            )
        });
        // SR_HEADLESS_AUDIO=1: the mixer runs (on its own clock with no device), for SR_AUDIO_CAPTURE
        let audio = std::env::var_os("SR_HEADLESS_AUDIO").is_some().then(sr_audio::Audio::start);
        log::write(Level::Info, format_args!("headless: null renderer, {}", if audio.is_some() { "sound mixed" } else { "no sound" }));
        let cfg = sr_runtime::Config {
            folder: game,
            c_root,
            exe: game_exe,
            run_for: args.seconds.map(std::time::Duration::from_secs_f64),
            backend: None,
            audio,
            interpolate: false,
            fps_cap: settings.fps_cap,
        };
        let result = sr_runtime::boot(cfg);
        match &result {
            Ok(code) => log::write(Level::Info, format_args!("game exited with status {code}")),
            Err(e) => log::write(Level::Error, format_args!("{e}")),
        }
        log::flush();
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let audio = sr_audio::Audio::start();
    audio.set_volumes(sr_audio::Volumes { master: settings.master_volume, music: settings.music_volume, sfx: settings.sfx_volume });
    audio.set_original_mixing(settings.original_mixing);
    let pad = Arc::new(Mutex::new(settings.pad.clone()));
    // CRT emulation: the shader library next to the program (crt-shaders.pak, generated from
    // ShaderGlass; without it the CRT tab says so) and the settings the renderer follows
    let crt_pack = match sr_crt::Pack::open(&sr_crt::pack::default_path()) {
        Ok(p) => {
            log::write(Level::Info, format_args!("crt: {} ({}): {} presets", p.path.display(), p.index.source, p.index.presets.len()));
            Some(Arc::new(p))
        }
        Err(e) => {
            log::write(Level::Info, format_args!("crt: no shader library ({}: {e})", sr_crt::pack::default_path().display()));
            None
        }
    };
    let crt = sr_crt::CrtLive::new(settings.crt_live(), crt_pack);
    crt_menu::set_data(&args.data);
    // the settings overlay (F12 / controller Back) and what its changes reach
    let overlay: sr_render::overlay::SharedMenu = Arc::new(Mutex::new(menu::build(&settings, &crt)));
    let menu_ctx: Arc<OnceLock<menu::Context>> = Arc::new(OnceLock::new());
    let keyboard_cell: Arc<OnceLock<Arc<sr_input::KeyboardState>>> = Arc::new(OnceLock::new());
    // the overlay has just opened: its display items follow the window (resized, moved to a monitor), and the game,
    // which stands still under it, lets go of any key it sees held
    let opened = {
        let (menu_ctx, keyboard_cell) = (menu_ctx.clone(), keyboard_cell.clone());
        move |m: &mut sr_render::overlay::Menu| {
            if let Some(ctx) = menu_ctx.get() {
                display::refresh_items(ctx, m, true);
            }
            if let Some(kb) = keyboard_cell.get() {
                for (code, _) in kb.snapshot().iter().enumerate().filter(|(_, down)| **down) {
                    kb.scancode(code as u8 | 0x80);
                    sr_runtime::events::push_scancode(code as u8 | 0x80);
                }
            }
        }
    };
    // Keys from the window, scripted keys and the controller's menu buttons: to the overlay
    // while it is open, otherwise to the guest (and the keyboard merge).
    let key_event = {
        let (overlay, menu_ctx, keyboard_cell, crt) = (overlay.clone(), menu_ctx.clone(), keyboard_cell.clone(), crt.clone());
        let after_e0 = Arc::new(AtomicBool::new(false));
        move |sc: u8| {
            // CRT emulation's hold key (ShaderGlass's hold-Tab): while it is down the game is
            // shown without the shader; never passed to the game (pressed while the settings
            // are open it is theirs; released, always the end of the hold)
            let extended = after_e0.swap(sc == 0xe0, Relaxed);
            let (hold, active) = {
                let s = crt.settings.lock().unwrap();
                (s.hold_scancode(), s.active)
            };
            if hold != 0 && active && sc != 0xe0 && !extended && sc & 0x7f == hold {
                let down = sc & 0x80 == 0;
                if !down {
                    crt.hold.store(false, Relaxed);
                    return;
                }
                if !overlay.lock().unwrap().open {
                    crt.hold.store(true, Relaxed);
                    return;
                }
            }
            let taken = {
                let mut m = overlay.lock().unwrap();
                let was_open = m.open;
                let back = matches!(sc & 0x7f, B_KEY | START_KEY);
                // (not the end of an extended key's code)
                let pauses = (sc == START_KEY || sc == 0x01 && !extended) && sr_runtime::profile::hioctane::can_pause();
                let taken = if was_open && back {
                    // B and Menu: back in the settings and the pause menu
                    m.key(sc & 0x80 | 0x01);
                    true
                } else if !was_open && pauses {
                    // Menu and Esc open the pause menu in a race, where the game itself leaves it at once
                    m.pause();
                    true
                } else {
                    m.key(sc)
                };
                if let Some(way) = m.leave.take() {
                    sr_runtime::profile::hioctane::leave(way == sr_render::overlay::Leave::Game);
                }
                if !m.changed.is_empty() {
                    if let Some(ctx) = menu_ctx.get() {
                        menu::apply(ctx, &mut m);
                    }
                }
                if !was_open && m.open {
                    opened(&mut m);
                }
                // closed: the CRT shader in use goes to the top of the recent ones
                if was_open && !m.open {
                    if let Some(ctx) = menu_ctx.get() {
                        crt_menu::closed(ctx, &mut m);
                    }
                }
                sr_runtime::events::MENU_OPEN.store(m.open, Relaxed);
                taken
            };
            if taken {
                return;
            }
            if let Some(kb) = keyboard_cell.get().filter(|_| !matches!(sc & 0x7f, B_KEY | START_KEY | sr_input::NEXT_VIEW_KEY)) {
                kb.scancode(sc);
            }
            to_game(sc);
        }
    };
    let input = sr_input::start(
        sr_input::InputConfig {
            pad: pad.clone(),
            keys: pad_keys(),
            script,
        },
        Box::new(|j, connected| sr_runtime::joystick::GAMEPORT.set(j.axes, j.buttons, connected)),
        Box::new(key_event.clone()),
        Box::new(|msg| log::write(Level::Info, format_args!("input: {msg}"))),
    );
    let _ = keyboard_cell.set(input.keyboard.clone());
    // SR_DETERMINISTIC=1: virtual time (diagnostics; see sr_runtime::time)
    if std::env::var_os("SR_DETERMINISTIC").is_some() {
        sr_runtime::time::set_deterministic(true);
    }
    sr_render::window::init_dpi();
    game_options(&settings);
    let key_sink = Box::new(key_event.clone());
    let mode = if args.fullscreen { sr_render::window::WindowMode::Borderless } else { settings.window };
    let window = match sr_render::window::spawn("Hi-Octane", settings.width, settings.height, mode, key_sink) {
        Ok(w) => w,
        Err(e) => {
            log::write(Level::Error, format_args!("cannot create the window: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let mut render = sr_render::RenderSettings {
        filter: args.filter.unwrap_or(settings.filter),
        vsync: settings.vsync,
        dump: args.dump.clone(),
        aspect: args.aspect.unwrap_or(settings.aspect),
        render_scale: settings.render_scale,
        exclusive_mode: settings.exclusive_resolution,
        show_fps: settings.show_fps,
        live: None,
        menu: Some(overlay.clone()),
        crt: Some(crt.clone()),
    };
    let live = sr_render::LiveRender::new(&render);
    render.live = Some(live.clone());
    let _ = menu_ctx.set(menu::Context {
        settings: Mutex::new(settings.clone()),
        path: settings_path.clone(),
        live,
        audio: audio.clone(),
        hwnd: window.hwnd,
        pad,
        crt: crt.clone(),
        data: args.data.clone(),
    });
    // the resolutions the window's monitor offers, the render scale's pixels
    if let Some(ctx) = menu_ctx.get() {
        display::refresh_items(ctx, &mut overlay.lock().unwrap(), true);
    }
    let backend = match sr_render::D3dBackend::new(&window, render) {
        Ok(b) => b,
        Err(e) => {
            log::write(Level::Error, format_args!("cannot initialise Direct3D 11: {e}"));
            return ExitCode::FAILURE;
        }
    };
    // closing the window ends the game
    let closed = window.closed.clone();
    std::thread::spawn(move || {
        while !closed.load(Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        log::write(Level::Info, format_args!("window closed"));
        log::flush();
        sr_runtime::terminate(0);
    });
    if let Some(script) = &args.keys {
        if let Err(e) = keyscript::spawn(script, key_event) {
            log::write(Level::Error, format_args!("--keys: {e}"));
            return ExitCode::from(2);
        }
    }
    let cfg = sr_runtime::Config {
        folder: game,
        c_root,
        exe: game_exe,
        run_for: args.seconds.map(std::time::Duration::from_secs_f64),
        backend: Some(Box::new(backend)),
        audio: Some(audio),
        // SR_INTERP=0 / 1 overrides the setting (diagnostics)
        interpolate: std::env::var("SR_INTERP").map(|v| v != "0").unwrap_or(settings.interpolate),
        fps_cap: settings.fps_cap,
    };
    sr_runtime::interp::set_vsync(settings.vsync);
    let result = sr_runtime::boot(cfg);
    match result {
        Ok(code) => {
            log::write(Level::Info, format_args!("game exited with status {code}"));
            log::flush();
            ExitCode::from(code as u8)
        }
        Err(e) => {
            log::write(Level::Error, format_args!("{e}"));
            log::flush();
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The controller's B and Menu: a key let go is the one that was pressed, whatever has changed since.
    #[test]
    fn own_codes_to_the_games_keys() {
        assert_eq!((game_scancode(0x1c), game_scancode(0x9c)), (Some(0x1c), Some(0x9c)));
        // (in the menus: no race is on here)
        assert_eq!((game_scancode(B_KEY), game_scancode(B_KEY | 0x80)), (Some(0x01), Some(0x81)));
        assert_eq!((game_scancode(START_KEY), game_scancode(START_KEY | 0x80)), (Some(0x01), Some(0x81)));
        // let go without having been pressed: nothing
        assert_eq!(game_scancode(START_KEY | 0x80), None);
    }
}
