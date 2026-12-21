//! Stage 4 survey: Hi-Octane's sprites (`SR_HIO_SPRITES=1`, diagnostics).
//!
//! The cars, pickups and effects are scaled sprites: the bucket handler for type-8 records (`47ad0`: an object, its
//! view position from `20ad0`) picks a sprite by the object's type and loads its set on demand (`453e0`), then
//! `46220(anchor)` blits it: source `[155cc8]` (rows of `[155cbc]` bytes, `[155cc0]` x `[155cc4]` texels, index 0
//! see-through), at screen `[155cb0]`, `[155cb4]` (the anchor: 0 top left, 1 / 2 offsets turned by the view's roll),
//! size `[155ca8]` x `[155cac]`, mirrored when `[155c9c]`, drawn by one of 8 variants `[155ccc]`, shaded by the
//! row `[155cb8]` (level x 256) of the shade table at `155cf8`. This
//! logs what a race draws: distinct sprites, their sizes, the objects and modes, every 300 shown frames.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

const RECORD_AT: u32 = 0x47ad0;
/// The 3D model drawer `31fa0(model word, matrix)`, its position (view space after `31690`) at `10ec80` + 10h.
const MODEL_AT: u32 = 0x31fa0;
const BLIT_AT: u32 = 0x46220;
const SRC: u32 = 0x155cc8;
const PITCH: u32 = 0x155cbc;
const SRC_W: u32 = 0x155cc0;
const SHADE: u32 = 0x155cb8;
const SRC_H: u32 = 0x155cc4;
const X: u32 = 0x155cb0;
const Y: u32 = 0x155cb4;
const W: u32 = 0x155ca8;
const H: u32 = 0x155cac;
const FLIP: u32 = 0x155c9c;
const COLOUR: u32 = 0x155ccc;

fn rd(a: u32) -> u32 {
    if mem::readable(a, 4) { unsafe { mem::rd32(a) } } else { 0 }
}

#[derive(Default)]
struct Survey {
    record: u32,
    frames: u32,
    blits: u32,
    /// (source, w, h) -> uses
    sprites: HashMap<(u32, u32, u32), u32>,
    /// object type -> blits
    types: BTreeMap<u32, u32>,
    /// (mode argument, colour mode, flip) -> blits
    modes: BTreeMap<(u32, u32, u32), u32>,
    samples: Vec<String>,
    /// model word -> draws
    models: BTreeMap<u32, u32>,
}

static SURVEY: Mutex<Option<Survey>> = Mutex::new(None);

fn on() -> bool {
    std::env::var_os("SR_HIO_SPRITES").is_some()
}

pub fn install(m: &mut Machine) -> Result<(), String> {
    if !on() {
        return Ok(());
    }
    *SURVEY.lock().unwrap() = Some(Survey::default());
    m.install_observer("hio sprites: an object's record (survey)", RECORD_AT, record)?;
    m.install_observer("hio sprites: a sprite blit (survey)", BLIT_AT, blit)?;
    m.install_observer("hio sprites: a 3D model (survey)", MODEL_AT, model)?;
    crate::info!("hio sprites: survey on");
    Ok(())
}

fn record(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some(s) = SURVEY.lock().unwrap().as_mut() {
        s.record = f.stack(1);
    }
    HookResult::Resume(tramp)
}

fn model(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let word = f.stack(1) & 0xffff;
    if let Some(s) = SURVEY.lock().unwrap().as_mut() {
        let e = s.models.entry(word).or_default();
        *e += 1;
        // the first time a model is seen (after a few): its descriptor, mesh header, first faces and vertices
        if *e == 20 {
            let l = |a: u32| m.img.link(a);
            let n = word & 0x1fff;
            let desc = rd(l(0x1423cc) + 4 * n);
            let hex = |a: u32, k: u32| if mem::readable(a, k) { format!("{:02x?}", unsafe { mem::slice(a, k) }) } else { "-".into() };
            let mi = rd(desc) & 0xffff;
            let mesh = rd(l(0x141a68) + 4 * mi);
            let ri = (rd(desc + 4)) & 0xffff;
            let rot = rd(l(0x141bfc) + 4 * ri);
            crate::info!("hio model {word:#x}: desc {desc:#x} {} mesh[{mi}] {mesh:#x} {} rot[{ri}] {rot:#x} {:?}", hex(desc, 16), hex(mesh, 0x1a), (0..9).map(|k| rd(rot + 4 * k) as i32).collect::<Vec<_>>());
            let (faces, verts) = (rd(mesh + 6), rd(mesh + 0xa));
            crate::info!("hio model {word:#x}: faces {faces:#x} {}", hex(faces, 48));
            crate::info!("hio model {word:#x}: verts {verts:#x} {}", hex(verts, 36));
            crate::info!("hio model {word:#x}: +12 {:#x} {}  +0e {:#x}", rd(mesh + 0x12), hex(rd(mesh + 0x12), 24), rd(mesh + 0xe));
            crate::info!("hio model {word:#x}: pos {:?}", (0..7).map(|k| rd(l(0x10ec80) + 4 * k) as i32).collect::<Vec<_>>());
        }
    }
    HookResult::Resume(tramp)
}

fn blit(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let l = |a: u32| m.img.link(a);
    let arg = f.stack(1);
    let (src, sw, sh, pitch, shade) = (rd(l(SRC)), rd(l(SRC_W)), rd(l(SRC_H)), rd(l(PITCH)), rd(l(SHADE)));
    let (x, y, w, h) = (rd(l(X)) as i32, rd(l(Y)) as i32, rd(l(W)) as i32, rd(l(H)) as i32);
    let flip = rd(l(FLIP)) & 0xff;
    let colour = rd(l(COLOUR));
    if let Some(s) = SURVEY.lock().unwrap().as_mut() {
        let rec = s.record;
        let obj = rd(rec + 8);
        let ty = rd(obj) & 0xff;
        let view = [rd(rec + 0xc) as i32, rd(rec + 0x10) as i32, rd(rec + 0x14) as i32];
        s.blits += 1;
        *s.sprites.entry((src, sw, sh)).or_default() += 1;
        *s.types.entry(ty).or_default() += 1;
        *s.modes.entry((arg, colour, flip)).or_default() += 1;
        if s.blits % 97 == 1 && s.samples.len() < 40 {
            let first = if mem::readable(src, 16) { format!("{:02x?}", unsafe { mem::slice(src, 16) }) } else { "-".into() };
            s.samples.push(format!(
                "type {ty:#x} obj {obj:#x} view {view:?} rec+18 {:#x} src {src:#x} {sw}x{sh} pitch {pitch} shade {shade:#x} -> ({x},{y}) {w}x{h} flip {flip} colour {colour:#x} mode {arg} first {first}",
                rd(rec + 0x18)
            ));
        }
    }
    HookResult::Resume(tramp)
}

/// Once per shown frame: the summary every 300.
pub fn frame() {
    let mut g = SURVEY.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    s.frames += 1;
    if s.frames % 300 != 0 || s.blits == 0 {
        return;
    }
    let area: u64 = s.sprites.keys().map(|k| (k.1 * k.2) as u64).sum();
    let mut sizes: Vec<(u32, u32)> = s.sprites.keys().map(|k| (k.1, k.2)).collect();
    sizes.sort();
    sizes.dedup();
    crate::info!(
        "hio sprites: frame {}: {} blits, {} distinct sprites ({} texels), {} sizes {:?}; types {:x?}; modes (arg, colour, flip) {:x?}",
        s.frames,
        s.blits,
        s.sprites.len(),
        area,
        sizes.len(),
        &sizes[..sizes.len().min(40)],
        s.types,
        s.modes
    );
    crate::info!("hio sprites: models (word -> draws) {:x?}", s.models);
    for t in s.samples.drain(..) {
        crate::info!("hio sprites:   {t}");
    }
}
