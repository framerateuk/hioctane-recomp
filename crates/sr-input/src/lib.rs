//! Controller input.
//!
//! The original game reads a joystick on the PC gameport. This crate turns a modern XInput controller (Xbox and
//! compatible pads, most wheels in XInput mode) into that joystick: four axes (-1023..1023) and three buttons, and its
//! other buttons into the game's keys.
//!
//! * axis 0: steering, axis 1: accelerate, axis 3: brake (axis 2 unused)
//! * button 1: minigun, button 2: missile, button 3: booster
//!
//! Each of those is mapped to a controller source (stick axis, half axis, trigger or button), with dead zones,
//! sensitivity and a response curve.
//!
//! The controller is polled on its own thread at 500 Hz; connecting and disconnecting is detected at any time (hot-plug).

pub mod script;
mod xinput;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Game units: full deflection.
pub const FULL: f32 = 1023.0;

/// A controller input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Full stick axis (-1..1): LX, LY, RX, RY.
    Axis(Stick),
    /// One half of a stick axis (0..1): `LX+`, `LY-`, ...
    HalfAxis(Stick, bool),
    LeftTrigger,
    RightTrigger,
    Button(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stick {
    LX,
    LY,
    RX,
    RY,
}

pub const BUTTONS: &[(&str, u16)] = &[
    ("A", 0x1000),
    ("B", 0x2000),
    ("X", 0x4000),
    ("Y", 0x8000),
    ("LB", 0x0100),
    ("RB", 0x0200),
    ("BACK", 0x0020),
    ("START", 0x0010),
    ("LS", 0x0040),
    ("RS", 0x0080),
    ("UP", 0x0001),
    ("DOWN", 0x0002),
    ("LEFT", 0x0004),
    ("RIGHT", 0x0008),
];

impl Source {
    pub fn parse(s: &str) -> Option<Source> {
        let u = s.trim().to_ascii_uppercase();
        let stick = |n: &str| match n {
            "LX" => Some(Stick::LX),
            "LY" => Some(Stick::LY),
            "RX" => Some(Stick::RX),
            "RY" => Some(Stick::RY),
            _ => None,
        };
        if u == "LT" {
            return Some(Source::LeftTrigger);
        }
        if u == "RT" {
            return Some(Source::RightTrigger);
        }
        if let Some(st) = stick(&u) {
            return Some(Source::Axis(st));
        }
        if u.len() == 3 {
            if let Some(st) = stick(&u[..2]) {
                match &u[2..] {
                    "+" => return Some(Source::HalfAxis(st, true)),
                    "-" => return Some(Source::HalfAxis(st, false)),
                    _ => {}
                }
            }
        }
        BUTTONS.iter().find(|(n, _)| *n == u).map(|&(_, b)| Source::Button(b))
    }

    pub fn name(&self) -> String {
        let st = |s: &Stick| format!("{s:?}");
        match self {
            Source::Axis(s) => st(s),
            Source::HalfAxis(s, pos) => format!("{}{}", st(s), if *pos { '+' } else { '-' }),
            Source::LeftTrigger => "LT".into(),
            Source::RightTrigger => "RT".into(),
            Source::Button(b) => BUTTONS.iter().find(|(_, x)| x == b).map(|(n, _)| n.to_string()).unwrap_or_default(),
        }
    }
}

/// Controller settings (the `[controller]` section of the settings file).
#[derive(Clone, Debug)]
pub struct PadSettings {
    /// Fraction of stick travel ignored around the center (0..0.9).
    pub steer_dead_zone: f32,
    /// Steering sensitivity: input multiplier before the curve (0.1..4).
    pub steer_sensitivity: f32,
    /// Steering response exponent: 1 = linear, >1 = finer near center.
    pub steer_curve: f32,
    /// Fraction of trigger travel ignored (0..0.9).
    pub trigger_dead_zone: f32,
    /// Throttle / brake response exponent.
    pub pedal_curve: f32,
    pub steer: Vec<Source>,
    pub accelerate: Vec<Source>,
    pub brake: Vec<Source>,
    /// The joystick's buttons: minigun, missile, booster.
    pub buttons: [Vec<Source>; 3],
    /// The next view (sent as NEXT_VIEW_KEY).
    pub next_view: Vec<Source>,
}

impl Default for PadSettings {
    fn default() -> Self {
        PadSettings {
            steer_dead_zone: 0.08,
            steer_sensitivity: 1.0,
            steer_curve: 1.0,
            trigger_dead_zone: 0.04,
            pedal_curve: 1.0,
            steer: vec![Source::Axis(Stick::LX)],
            accelerate: vec![Source::RightTrigger],
            brake: vec![Source::LeftTrigger],
            // X, B, A
            buttons: [vec![Source::Button(0x4000)], vec![Source::Button(0x2000)], vec![Source::Button(0x1000)]],
            // Y
            next_view: vec![Source::Button(0x8000)],
        }
    }
}

/// Raw controller state (XInput layout).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadState {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

impl PadState {
    fn stick(&self, s: Stick) -> f32 {
        let v = match s {
            Stick::LX => self.lx,
            Stick::LY => self.ly,
            Stick::RX => self.rx,
            Stick::RY => self.ry,
        };
        (v as f32 / 32767.0).clamp(-1.0, 1.0)
    }
}

fn dead_zone(x: f32, dz: f32) -> f32 {
    let a = x.abs();
    if a <= dz { 0.0 } else { ((a - dz) / (1.0 - dz)).min(1.0) * x.signum() }
}

/// Value of one source after dead zones: -1..1 for full axes, 0..1 for everything else.
fn source_value(p: &PadState, s: Source, cfg: &PadSettings) -> f32 {
    match s {
        Source::Axis(st) => dead_zone(p.stick(st), cfg.steer_dead_zone),
        Source::HalfAxis(st, pos) => {
            let v = dead_zone(p.stick(st), cfg.steer_dead_zone);
            if pos { v.max(0.0) } else { (-v).max(0.0) }
        }
        Source::LeftTrigger => dead_zone(p.lt as f32 / 255.0, cfg.trigger_dead_zone),
        Source::RightTrigger => dead_zone(p.rt as f32 / 255.0, cfg.trigger_dead_zone),
        Source::Button(b) => (p.buttons & b != 0) as u8 as f32,
    }
}

/// Strongest of several sources (by magnitude).
fn strongest(p: &PadState, list: &[Source], cfg: &PadSettings) -> f32 {
    list.iter().map(|&s| source_value(p, s, cfg)).fold(0.0f32, |a, v| if v.abs() > a.abs() { v } else { a })
}

/// Joystick output: axes in game units, button bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Joystick {
    pub axes: [i32; 4],
    pub buttons: u32,
}

/// Map a controller state to the virtual joystick.
pub fn map(p: &PadState, cfg: &PadSettings) -> Joystick {
    let mut steer = strongest(p, &cfg.steer, cfg);
    if steer != 0.0 {
        let m = (steer.abs() * cfg.steer_sensitivity).min(1.0).powf(cfg.steer_curve);
        steer = m * steer.signum();
    }
    let pedal = |list: &[Source]| strongest(p, list, cfg).abs().min(1.0).powf(cfg.pedal_curve);
    let units = |x: f32| (FULL * x.clamp(-1.0, 1.0)).round() as i32;
    let buttons = cfg.buttons.iter().enumerate().fold(0, |b, (i, list)| b | ((strongest(p, list, cfg) >= 0.5) as u32) << i);
    Joystick { axes: [units(steer), units(pedal(&cfg.accelerate)), 0, units(pedal(&cfg.brake))], buttons }
}

/// Pseudo scancode sent to the key sink when the controller's next view input is pressed
/// (no PC key uses it; the application turns it into the game's view keys).
pub const NEXT_VIEW_KEY: u8 = 0x7e;

pub type JoystickSink = Box<dyn Fn(Joystick, bool) + Send>;
pub type KeySink = Box<dyn Fn(u8) + Send>;
pub type LogSink = Box<dyn Fn(&str) + Send>;

/// Which keys are held (fed by the window and the controller's keys).
pub struct KeyboardState {
    down: Mutex<[bool; 128]>,
    e0: AtomicU32,
}

impl Default for KeyboardState {
    fn default() -> Self {
        KeyboardState { down: Mutex::new([false; 128]), e0: AtomicU32::new(0) }
    }
}

impl KeyboardState {
    /// Track a PC scancode byte (set 1, with E0 prefixes).
    pub fn scancode(&self, sc: u8) {
        if sc == 0xe0 {
            self.e0.store(1, Ordering::Relaxed);
            return;
        }
        self.e0.store(0, Ordering::Relaxed);
        self.down.lock().unwrap()[(sc & 0x7f) as usize] = sc & 0x80 == 0;
    }

    /// Which make codes are held.
    pub fn snapshot(&self) -> [bool; 128] {
        *self.down.lock().unwrap()
    }
}

pub struct InputConfig {
    /// Controller mapping and tuning; may be changed while running (settings overlay).
    pub pad: Arc<Mutex<PadSettings>>,
    /// The controller's keys: each source held (>= half way) holds the key, PC make code and extended flag.
    pub keys: Vec<(Source, u8, bool)>,
    /// Scripted controller instead of XInput (tests): see [`script`].
    pub script: Option<script::Script>,
}

pub struct Input {
    pub keyboard: Arc<KeyboardState>,
}

/// First connected controller slot, if any.
pub fn connected_controller() -> Option<u32> {
    (0..4).find(|&i| xinput::get(i).is_some())
}

/// Start the polling thread.
pub fn start(cfg: InputConfig, joy: JoystickSink, keys: KeySink, log: LogSink) -> Input {
    let keyboard = Arc::new(KeyboardState::default());
    let kb = keyboard.clone();
    std::thread::Builder::new()
        .name("input".into())
        .spawn(move || run(cfg, kb, joy, keys, log))
        .expect("input thread");
    Input { keyboard }
}

fn run(cfg: InputConfig, kb: Arc<KeyboardState>, joy: JoystickSink, keys: KeySink, log: LogSink) {
    const PERIOD: Duration = Duration::from_millis(2);
    let timer = xinput::Timer::new();
    let start = Instant::now();
    let mut slot: Option<u32> = None;
    let mut last_scan = None::<Instant>;
    let mut key_down = [false; 128];
    let mut view_down = false;
    let mut last = None;
    loop {
        let now = Instant::now();
        let state = if let Some(sc) = &cfg.script {
            Some(sc.state_at(now.duration_since(start).as_secs_f64()))
        } else {
            if let Some(s) = slot {
                if xinput::get(s).is_none() {
                    log(&format!("controller {} disconnected", s + 1));
                    slot = None;
                }
            }
            // XInput is slow on empty slots: look for a controller once a second
            if slot.is_none() && last_scan.is_none_or(|t: Instant| now.duration_since(t) >= Duration::from_secs(1)) {
                last_scan = Some(now);
                if let Some(s) = connected_controller() {
                    log(&format!("controller {} connected", s + 1));
                    slot = Some(s);
                }
            }
            slot.and_then(xinput::get)
        };
        let p = state.unwrap_or_default();
        let pad = cfg.pad.lock().unwrap().clone();
        let out = (map(&p, &pad), state.is_some());
        if last != Some(out) {
            joy(out.0, out.1);
            last = Some(out);
        }
        let view = strongest(&p, &pad.next_view, &pad) >= 0.5;
        if view && !view_down {
            keys(NEXT_VIEW_KEY);
        }
        view_down = view;
        for &(_, code, ext) in &cfg.keys {
            // several sources may share a key: it is down while any of them is
            let is = cfg.keys.iter().any(|&(src, c, _)| c == code && source_value(&p, src, &pad) >= 0.5);
            if is != key_down[code as usize] {
                key_down[code as usize] = is;
                let sc = if is { code } else { code | 0x80 };
                if ext {
                    keys(0xe0);
                    kb.scancode(0xe0);
                }
                keys(sc);
                kb.scancode(sc);
            }
        }
        timer.wait(PERIOD);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sources() {
        assert_eq!(Source::parse("lx"), Some(Source::Axis(Stick::LX)));
        assert_eq!(Source::parse("RY-"), Some(Source::HalfAxis(Stick::RY, false)));
        assert_eq!(Source::parse("RT"), Some(Source::RightTrigger));
        assert_eq!(Source::parse("rb"), Some(Source::Button(0x0200)));
        assert_eq!(Source::parse("Q"), None);
        for &(n, b) in BUTTONS {
            assert_eq!(Source::Button(b).name(), n);
        }
    }

    #[test]
    fn steering_mapping() {
        let cfg = PadSettings::default();
        let at = |lx: i16| map(&PadState { lx, ..Default::default() }, &cfg).axes[0];
        assert_eq!(at(0), 0);
        assert_eq!(at(1000), 0); // inside the 8% dead zone
        assert_eq!(at(32767), 1023);
        assert_eq!(at(-32768), -1023);
        // monotonic
        let mut prev = -2000;
        for x in (-32767..=32767).step_by(257) {
            let v = at(x as i16);
            assert!(v >= prev);
            prev = v;
        }
        // linear without a dead zone
        let cfg = PadSettings { steer_dead_zone: 0.0, ..Default::default() };
        assert_eq!(map(&PadState { lx: 16384, ..Default::default() }, &cfg).axes[0], 512);
    }

    #[test]
    fn pedals_and_buttons() {
        let cfg = PadSettings::default();
        let j = map(&PadState { rt: 255, lt: 128, buttons: 0x4000, ..Default::default() }, &cfg);
        assert_eq!(j.axes[1], 1023);
        assert!(j.axes[3] > 450 && j.axes[3] < 550, "{}", j.axes[3]);
        assert_eq!(j.buttons, 1);
        // B the missile, A the booster; Y (the next view) is no button of the joystick
        let j = |buttons| map(&PadState { buttons, ..Default::default() }, &cfg);
        assert_eq!((j(0x2000).buttons, j(0x1000).buttons, j(0x8000).buttons, j(0x8000).axes), (2, 4, 0, [0; 4]));
    }
}
