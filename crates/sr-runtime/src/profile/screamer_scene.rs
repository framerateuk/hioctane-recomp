//! Stage 4: Screamer's world as a scene for the native renderer (`sr_scene`), read from the game's memory.
//!
//! Screamer's engine is the ancestor of Rally's (`docs/re/native/world.md`, `polygons.md`): the same grid of
//! cells with two object lists, 40h-byte objects, models with parts (one detail level only), parts with a
//! vertex list (+1Ch), a texture-coordinate table (+24h, 6 bytes per vertex, indexed by the vertex offset) and
//! 16 polygon orders (+28h), polygons with a material word (+4, a byte offset into the material table), a vertex
//! count (+6) and vertex offsets (+8). Materials are 16-byte entries: +0 type, +4 frame list offset, +8 width,
//! +0Ch height; a frame list is a count, the average colour, then one texel offset per frame, into the same
//! block: 8-bit texels in rows of 256 bytes (the texture's u wraps inside its row), shown through the DAC
//! palette. The rasteriser's texel is `(u, v) * (width, height) / 256` (STARTH `d5643`), as Rally's.
//!
//! `SR_S1_SCENE_CHECK=1` (diagnostics): builds the scene once in a race and then compares every part the engine
//! transforms (observer after the transform's call) with the scene: each vertex through the object's transform
//! and the camera against the engine's view position. Summaries go to the log (`s1 scene: check`).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;
use crate::native::scene::{Instance, Material, Mesh, MeshRange, Mipmaps, SceneData, TexFormat, TextureData, Transform, Vertex};
use crate::native::transforms::{Affine, rotation};

/// Link addresses and projection of one program (STARTH, or STARTL by `tools2/h2l.py`).
#[derive(Clone, Copy, Debug)]
pub struct Addrs {
    /// Row table pointer of the world grid.
    pub rows: u32,
    /// Model pointer table pointer; the material table pointer is the dword after it.
    pub models: u32,
    /// Camera structure pointer (angles +0, position +0Ch).
    pub camera: u32,
    /// Projection centre row.
    pub cy: u32,
    /// The object block (`+0` model, `+10h` part data, `+18h` vertex list, `+D8h` object as listed).
    pub block: u32,
    /// View positions of the transformed vertices: 12 bytes per vertex (x, y, z dwords).
    pub view_pos: u32,
    /// The instruction after the transform's call (`81b35 call 835c0` in STARTH).
    pub after_transform: u32,
    /// The world draw (`81ab0`: sky, cells, moving objects, sort, draw), the sky (`83ca8`), the cells'
    /// collection (`83354`: (distance, object) pairs from `list`, count at `count`).
    pub world_fn: u32,
    pub sky_fn: u32,
    pub cells_fn: u32,
    pub list: u32,
    pub count: u32,
    /// Back buffer pointer (640 bytes a row in STARTH), last row of the view, ground colour (four indices),
    /// sky picture pointer (512 x 256), the pitch's Q14 sine (`82c14`).
    pub back: u32,
    pub view_h: u32,
    pub ground: u32,
    pub sky_pic: u32,
    pub pitch: u32,
    /// Picture size, projection centre column and focal length (grid pixels).
    pub width: u32,
    pub height: u32,
    pub centre: f64,
    pub focal: f64,
    /// Rows of the picture per row of the game's projection: STARTH projects into a 640 x 400 view and shows it
    /// stretched over the picture's 480 rows (measured against its picture: y = 1.2 y', x = x').
    pub stretch: f64,
}

pub const STARTH: Addrs = Addrs {
    rows: 0x102fa4,
    models: 0x121540,
    camera: 0x8a7ac,
    cy: 0x8a7dc,
    block: 0x84454,
    view_pos: 0x5f308,
    after_transform: 0x81b3a,
    world_fn: 0x81ab0,
    sky_fn: 0x83ca8,
    cells_fn: 0x83354,
    list: 0x50330,
    count: 0x82488,
    back: 0x121528,
    view_h: 0x8a7c4,
    ground: 0x8a7bc,
    sky_pic: 0x1214e8,
    pitch: 0x824cc,
    width: 640,
    height: 480,
    centre: 319.0,
    focal: 256.0,
    stretch: 1.2,
};

pub const STARTL: Addrs = Addrs {
    rows: 0x102fa0,
    models: 0x12153c,
    camera: 0x8a4fc,
    cy: 0x8a52c,
    block: 0x841a4,
    view_pos: 0x5f0c8,
    after_transform: 0x818fa,
    world_fn: 0x81870,
    sky_fn: 0x83a68,
    cells_fn: 0x83114,
    list: 0x500f0,
    count: 0x82248,
    back: 0x121524,
    view_h: 0x8a514,
    ground: 0x8a50c,
    sky_pic: 0x1214e4,
    pitch: 0x8228c,
    width: 320,
    height: 200,
    centre: 159.0,
    stretch: 1.0,
    // half STARTH's, as the picture (not yet checked against STARTL's transform)
    focal: 128.0,
};

/// The projection's reciprocal table is not the program's own (STARTH `4badc`, 1000000h / (z - 256)): at start-up
/// `8bcd8` puts the one from `TABS\PERSP01.TAB` (pointer at `1214ECh`) into the transform (`83664`) and the moving
/// objects' cull (`8abd3`): entry z (-65536 to 127) = 1000000h / (2z - 256), i.e. a focal length of 256 grid pixels
/// (STARTH) with the eye 128 behind the camera.
pub const EYE: f64 = 128.0;

static ADDRS: OnceLock<Addrs> = OnceLock::new();

pub fn addrs() -> Option<&'static Addrs> {
    ADDRS.get()
}

fn check_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("SR_S1_SCENE_CHECK").is_ok_and(|v| v != "0"))
}

/// Install for one program (`cstart == 1`: STARTL).
pub fn install(m: &mut Machine, startl: bool) -> Result<(), String> {
    let a = if startl { STARTL } else { STARTH };
    let _ = ADDRS.set(a);
    if check_wanted() {
        m.install_observer("s1 scene check (after the part transform)", a.after_transform, after_transform)?;
    }
    if dots_wanted() && !startl {
        m.install_observer("s1 native: world draw (camera, scene)", a.world_fn, world_draw)?;
        m.install_observer("s1 dots: after the world draw", 0x1fffc, dots)?;
        if !check_wanted() {
            m.install_observer("s1 dots: cy probe (after the part transform)", a.after_transform, cy_probe)?;
        }
        crate::info!("s1 dots: on");
        return Ok(());
    }
    if native_wanted() {
        if startl {
            crate::info!("s1 native: STARTH only for now (STARTL draws its own world)");
        } else {
            m.install_observer("s1 native: world draw (camera, scene)", a.world_fn, world_draw)?;
            m.install_observer("s1 native: sky (skipped under the native view)", a.sky_fn, sky)?;
            // after its first instruction (`call 830c8`, the visible cells: harmless), where it starts filling
            m.install_observer("s1 native: cell collection (skipped under the native view)", a.cells_fn + 5, cells)?;
            crate::vga::set_underlay(underlay);
            // the rasteriser's dispatch: under the native view the see-through polygons (type E0h: the shadows,
            // which darken what is under them) are skipped
            m.install_observer("s1 native: polygon dispatch (see-through types skipped)", 0x843b0, poly_types)?;
            crate::info!("s1 native: on");
        }
    }
    Ok(())
}

/// `SR_S1_NATIVE=1`: the world through the native renderer (stage 4). `SR_S1_NATIVE=fake` (diagnostics, for
/// headless runs without a renderer): the game skips its sky and world as if the native view were drawn.
fn native_wanted() -> bool {
    std::env::var("SR_S1_NATIVE").is_ok_and(|v| v != "0")
}
/// `SR_S1_DOTS=1` (diagnostics, STARTH, without the native view): the scene's vertices projected with the
/// native view's camera drawn as dots over the game's own picture, to see that they sit on its world.
fn dots_wanted() -> bool {
    std::env::var("SR_S1_DOTS").is_ok_and(|v| v != "0")
}
fn native_fake() -> bool {
    std::env::var("SR_S1_NATIVE").is_ok_and(|v| v == "fake")
}

fn rd(a: u32) -> u32 {
    unsafe { mem::rd32(a) }
}
fn rd16s(a: u32) -> i32 {
    (unsafe { mem::rd16(a) }) as i16 as i32
}

/// The scene and what goes with it.
#[derive(Clone, Debug, Default)]
pub struct Build {
    pub scene: SceneData,
    /// Mesh of each model index (None: the model has no polygons).
    pub model_mesh: Vec<Option<u32>>,
    /// Per static: the object's address (for the check).
    pub objects: Vec<u32>,
    /// Objects of animated models (model +10h >= 0) and their meshes: placed per frame.
    pub animated: Vec<(u32, u32)>,
    pub summary: String,
}

/// The 256-entry palette as 0x00RRGGBB from the DAC's 6-bit values.
fn palette() -> Box<[u32; 256]> {
    let dac = crate::vga::palette();
    let mut p = Box::new([0u32; 256]);
    for (o, c) in p.iter_mut().zip(dac.iter()) {
        let e = |v: u8| ((v as u32 & 63) << 2) | ((v as u32 & 63) >> 4);
        *o = (e(c[0]) << 16) | (e(c[1]) << 8) | e(c[2]);
    }
    p
}

/// A texture of `w` x `h` texels at `at` (rows of 256 bytes, u wrapping inside the row).
fn texture(at: u32, w: u32, h: u32, pal: &[u32; 256]) -> Option<TextureData> {
    let base = at & !0xff;
    let u0 = at & 0xff;
    if w == 0 || h == 0 || w > 256 || h > 1024 || !mem::readable(base, 256 * h) {
        return None;
    }
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            px.push(unsafe { mem::rd8(base + 256 * y + ((u0 + x) & 0xff)) });
        }
    }
    Some(TextureData { width: w, height: h, format: TexFormat::Indexed8 { palette: Box::new(*pal) }, pixels: px, mipmaps: Mipmaps::None, key: None })
}

/// Build the scene of the loaded track.
pub fn build(m: &Machine) -> Option<Build> {
    let a = addrs()?;
    let t = rd(m.img.link(a.models));
    let mt = rd(m.img.link(a.models + 4));
    let rows = rd(m.img.link(a.rows));
    if !mem::readable(t, 4) || !mem::readable(mt, 16) || !mem::readable(rows, 1024) {
        return None;
    }
    let started = std::time::Instant::now();
    let pal = palette();
    let mut b = Build::default();
    let mut scene = SceneData::default();
    let sc = &mut scene;
    // materials by material word
    let mut mats: BTreeMap<u32, Option<u32>> = BTreeMap::new();
    let mut types: BTreeMap<u32, u32> = BTreeMap::new();
    let mut material = |w: u32, sc: &mut SceneData| -> Option<u32> {
        if let Some(&id) = mats.get(&w) {
            return id;
        }
        let e = mt + w;
        let id = (|| {
            if !mem::readable(e, 16) {
                return None;
            }
            let (ty, fl, tw, th) = (rd(e), rd(e + 4), rd(e + 8), rd(e + 12));
            *types.entry(ty).or_default() += 1;
            if fl == 0 || !mem::readable(mt + fl, 12) {
                return None;
            }
            let first = rd(mt + fl + 8);
            let tex = texture(mt + first, tw.min(256), th, &pal)?;
            let ti = sc.textures.len() as u32;
            sc.textures.push(tex);
            let mat = match ty & 0xf0 {
                // see-through types: texel 0 is a hole (to be confirmed in the rasteriser)
                0x30..=0x70 => Material::chroma_key(ti, pal[0]),
                _ => Material::opaque(ti),
            };
            let mi = sc.materials.len() as u32;
            sc.materials.push(mat);
            Some(mi)
        })();
        mats.insert(w, id);
        id
    };
    let mut n_models = 0u32;
    while n_models < 4096 {
        let p = rd(t + 4 * n_models);
        if p == u32::MAX || p < 0x10000 || !mem::readable(p, 0x60) {
            break;
        }
        n_models += 1;
    }
    let (mut polys, mut skipped) = (0u32, 0u32);
    for i in 0..n_models {
        let md = rd(t + 4 * i);
        let np = rd(md + 0x14).min(16);
        let mut ranges: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut verts: Vec<Vertex> = Vec::new();
        for k in 0..np {
            let off = rd(md + 0x18 + 4 * k);
            if off == 0 || off > 0x10_0000 || !mem::readable(md + off, 0x70) {
                continue;
            }
            let pd = md + off;
            let vl = md + rd(pd + 0x1c);
            let uvo = rd(pd + 0x24);
            let uvt = (uvo != u32::MAX).then_some(md + uvo);
            // part placement (Rally: model + [part +0Ch], angles +4, position +10h)
            let place = {
                let pl = md + rd(pd + 0x0c);
                if rd(pd + 0x0c) != 0 && mem::readable(pl, 0x1c) {
                    let g = |o: u32| rd(pl + o) as i32 as f64;
                    Affine::new(rotation([g(4), g(8), g(12)]), [g(0x10), g(0x14), g(0x18)])
                } else {
                    Affine::IDENTITY
                }
            };
            let mut seen = std::collections::BTreeSet::new();
            for o in 0..16u32 {
                let ord = pd + rd(pd + 0x28 + 4 * o);
                for j in 0..4096u32 {
                    if !mem::readable(ord + 2 * j, 2) {
                        break;
                    }
                    let po = rd16s(ord + 2 * j);
                    if po <= 0 {
                        break;
                    }
                    seen.insert(po as u32);
                }
            }
            for po in seen {
                let pr = pd + po;
                if !mem::readable(pr, 0x24) {
                    continue;
                }
                let w = unsafe { mem::rd16(pr + 4) } as u32;
                let n = unsafe { mem::rd16(pr + 6) } as u32;
                if !(3..=8).contains(&n) {
                    skipped += 1;
                    continue;
                }
                let Some(mi) = material(w, sc) else {
                    skipped += 1;
                    continue;
                };
                let nrm = [rd(pr + 0x14) as i32 as f32 / 16384.0, rd(pr + 0x18) as i32 as f32 / 16384.0, rd(pr + 0x1c) as i32 as f32 / 16384.0];
                let base = verts.len() as u32;
                for j in 0..n {
                    let vo = unsafe { mem::rd16(pr + 8 + 2 * j) } as u32;
                    let p = [rd16s(vl + vo), rd16s(vl + vo + 2), rd16s(vl + vo + 4)].map(|c| c as f64);
                    let p = place.apply(p);
                    let uv = uvt.map_or([0.0; 2], |u| [rd16s(u + vo) as f32 / 256.0, rd16s(u + vo + 2) as f32 / 256.0]);
                    verts.push(Vertex { pos: p.map(|c| c as f32), normal: nrm, uv, color: [255; 4] });
                }
                let r = ranges.entry(mi).or_default();
                for j in 1..n - 1 {
                    r.extend_from_slice(&[base, base + j, base + j + 1]);
                }
                polys += 1;
            }
        }
        if verts.is_empty() {
            b.model_mesh.push(None);
            continue;
        }
        let mut mesh = Mesh { vertices: verts, ..Default::default() };
        for (mi, idx) in ranges {
            let s = mesh.indices.len() as u32;
            mesh.indices.extend(idx);
            mesh.ranges.push(MeshRange { material: mi, indices: s..mesh.indices.len() as u32 });
        }
        b.model_mesh.push(Some(sc.meshes.len() as u32));
        sc.meshes.push(mesh);
    }
    // statics: every object of every cell
    let mut cells = 0;
    for r in 0..256u32 {
        let row = rd(rows + 4 * r);
        if row as i32 <= 0 || !mem::readable(row, 1024) {
            continue;
        }
        for c in 0..256u32 {
            let cell = rd(row + 4 * c);
            if cell as i32 <= 0 || !mem::readable(cell, 0x28) {
                continue;
            }
            cells += 1;
            for list in 0..2u32 {
                let (base, n) = (rd(cell + 4 * list), rd(cell + 0x14 + 4 * list));
                if n > 10000 || !mem::readable(base, n * 0x40) {
                    continue;
                }
                for k in 0..n {
                    let o = base + 0x40 * k;
                    let model = rd(o);
                    let Some(Some(mesh)) = b.model_mesh.get(model as usize) else { continue };
                    if rd(rd(t + 4 * model) + 0x10) as i32 >= 0 {
                        // animated (model +10h = frame count): placed per frame
                        b.animated.push((o, *mesh));
                        continue;
                    }
                    sc.statics.push(Instance::new(*mesh, object_transform(o)));
                    b.objects.push(o);
                }
            }
        }
    }
    b.scene = scene;
    let sc = &b.scene;
    b.summary = format!(
        "{} models ({} meshes), {polys} polygons ({skipped} skipped), {} materials, {} textures, material types {:x?}, {cells} cells, {} statics, {} animated, {} ms",
        n_models,
        sc.meshes.len(),
        sc.materials.len(),
        sc.textures.len(),
        types,
        sc.statics.len(),
        b.animated.len(),
        started.elapsed().as_millis()
    );
    Some(b)
}

/// Model -> world of a world object: angles at +14h, +18h, +1Ch, position at +8, +0Ch, +10h.
fn full_world<T: Into<f64>>(a: &Affine, v: [T; 3]) -> [f64; 3] {
    a.apply(v.map(Into::into))
}

pub fn object_affine(o: u32) -> Affine {
    let g = |k: u32| rd(o + k) as i32 as f64;
    Affine::new(rotation([g(0x14), g(0x18), g(0x1c)]), [g(8), g(0x0c), g(0x10)])
}

fn object_transform(o: u32) -> Transform {
    let a = object_affine(o);
    let mut basis = [0f32; 9];
    for i in 0..3 {
        for j in 0..3 {
            basis[i * 3 + j] = a.r[i][j] as f32;
        }
    }
    Transform { basis, origin: a.t }
}

fn transpose(r: crate::native::transforms::Mat3) -> crate::native::transforms::Mat3 {
    [[r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]], [r[0][2], r[1][2], r[2][2]]]
}

/// World -> view of the camera structure at `cam` as the engine draws it: the view matrix (camera +48h) is built
/// from `7FFh - angle` (STARTH `82c9d`, `8b66a`), i.e. the rotation of the angles plus one unit each, transposed;
/// the position at +0Ch.
pub fn camera_view(cam: u32) -> Affine {
    let g = |k: u32| rd(cam + 4 * k) as i32 as f64;
    Affine::new(rotation([g(0) + 1.0, g(1) + 1.0, g(2) + 1.0]), [g(3), g(4), g(5)]).inverse()
}

// ---------------------------------------------------------------------------------------------------------------
// The check

#[derive(Default)]
struct Check {
    build: Option<Build>,
    parts: u32,
    vertices: u64,
    max_err: f64,
    sum_err: f64,
    bad: u32,
    skipped: u32,
    reported: bool,
    /// Screen check: vertices compared, sums of (game - ours) and (game - paper) in x and y, largest |dy|.
    scr: (u64, [f64; 4], f64),
    scr_logged: u32,
}

thread_local! { static CHECK: std::cell::RefCell<Check> = std::cell::RefCell::new(Check::default()); }

fn after_transform(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    CHECK.with(|c| {
        let mut c = c.borrow_mut();
        if c.build.is_none() {
            match build(m) {
                Some(b) => {
                    crate::info!("s1 scene: {}", b.summary);
                    c.build = Some(b);
                }
                None => return,
            }
        }
        let blk = m.img.link(a.block);
        let mut obj = rd(blk + 0xd8);
        if std::env::var_os("SR_S1_SCENE_CHECK_FLAGGED").is_some() {
            if obj & 0x4000_0000 == 0 {
                c.skipped += 1;
                return;
            }
            obj &= !0x4000_0000;
        }
        let md = rd(blk);
        let pd = rd(blk + 0x10);
        if obj & 0x4000_0000 != 0 || !mem::readable(obj, 0x40) || !mem::readable(pd, 0x70) || rd(md + 0x10) as i32 >= 0 {
            c.skipped += 1;
            return;
        }
        let cam = rd(m.img.link(a.camera));
        if !mem::readable(cam, 0x18) {
            return;
        }
        if std::env::var_os("SR_S1_SCENE_CHECK_PITCH").is_some() && !(1900..=2020).contains(&(rd(cam) as i32)) {
            return;
        }
        let view = camera_view(cam);
        let place = {
            let pl = md + rd(pd + 0x0c);
            if rd(pd + 0x0c) != 0 && mem::readable(pl, 0x1c) {
                let q = |o: u32| rd(pl + o) as i32 as f64;
                Affine::new(rotation([q(4), q(8), q(12)]), [q(0x10), q(0x14), q(0x18)])
            } else {
                Affine::IDENTITY
            }
        };
        let full = view.after(&object_affine(obj)).after(&place);
        let vl = md + rd(pd + 0x1c);
        let vp = m.img.link(a.view_pos);
        // the screen as the game projected it (STARTH 83684: es:[6 i], y low word, x high word), as the
        // formula on paper gives it from its view positions and live table, and as our camera does
        let scr = if a.cy == 0x8a7dc {
            let sel = unsafe { mem::rd16(m.img.link(0x12149c)) };
            let base = crate::sel::SELBASE[(sel >> 3) as usize].load(std::sync::atomic::Ordering::Relaxed);
            let table = rd(m.img.link(0x83664));
            (base != crate::sel::NO_SELECTOR).then_some((base, table))
        } else {
            None
        };
        let world = object_affine(obj).after(&place);
        let fs_cam: [i32; 6] = std::array::from_fn(|k| rd(cam + 4 * k as u32) as i32);
        let cy_now = rd(m.img.link(a.cy)) as i32 as f64;
        let ours = {
            let c = fs_cam.map(|v| v as f64);
            let r = rotation([c[0] + 1.0, c[1] + 1.0, c[2] + 1.0]);
            let pos = [0, 1, 2].map(|i| c[3 + i] + EYE * r[i][2]);
            (r, pos)
        };
        let mut worst = (0.0f64, [0.0; 3], [0i32; 3], 0u32);
        for i in 0..4096u32 {
            let v = vl + 6 * i;
            if !mem::readable(v, 6) || rd16s(v) == 0x7fff {
                break;
            }
            let p = full.apply([rd16s(v), rd16s(v + 2), rd16s(v + 4)].map(|x| x as f64));
            let e = [rd(vp + 12 * i) as i32, rd(vp + 12 * i + 4) as i32, rd(vp + 12 * i + 8) as i32];
            if let Some((base, table)) = scr {
                let g = rd(base + 6 * i);
                if g != 0x1000_1000 && (-65536..-200).contains(&e[2]) {
                    let (gx, gy) = ((g >> 16) as i16 as f64, g as u16 as i16 as f64);
                    let t = rd(table.wrapping_add((4 * e[2]) as u32)) as i32 as f64;
                    let (px, py) = (319.0 + e[0] as f64 * t / 32768.0, cy_now + e[1] as f64 * t / 32768.0);
                    let w = full_world(&world, [rd16s(v), rd16s(v + 2), rd16s(v + 4)]);
                    let (r, pos) = &ours;
                    let d = [0, 1, 2].map(|k| w[k] - pos[k]);
                    let q = [0, 1, 2].map(|k| -(r[0][k] * d[0] + r[1][k] * d[1] + r[2][k] * d[2]));
                    let (ox, oy) = (319.0 + 256.0 * q[0] / q[2], cy_now + 256.0 * q[1] / q[2]);
                    c.scr.0 += 1;
                    for (k, dv) in [gx - ox, gy - oy, gx - px, gy - py].into_iter().enumerate() {
                        c.scr.1[k] += dv;
                    }
                    c.scr.2 = c.scr.2.max((gy - oy).abs());
                    if c.scr_logged < 12 && c.parts % 97 == 0 && (1900..=2020).contains(&fs_cam[0]) {
                        c.scr_logged += 1;
                        crate::info!(
                            "s1 scene: screen: view {e:?} table {t} cy {cy_now}: game ({gx}, {gy}) paper ({px:.1}, {py:.1}) ours ({ox:.1}, {oy:.1}) view ours {q:.1?}"
                        );
                    }
                }
            }
            let err = (0..3).map(|k| (p[k] - e[k] as f64).abs()).fold(0.0, f64::max);
            c.vertices += 1;
            c.sum_err += err;
            if err > worst.0 {
                worst = (err, p, e, i);
            }
        }
        c.parts += 1;
        c.max_err = c.max_err.max(worst.0);
        if worst.0 > 8.0 {
            c.bad += 1;
            if c.bad <= 2 {
                crate::info!("s1 scene: check: camera {cam:#x}: {}", (0..30).map(|k| format!("{:x}", rd(cam + 4 * k))).collect::<Vec<_>>().join(" "));
                let pr = blk + 0x0c;
                let rec = rd(pr);
                if mem::readable(rec, 0x150) {
                    crate::info!("s1 scene: check: part record {rec:#x} +118h: {}", (0..12).map(|k| format!("{}", rd(rec + 0x118 + 4 * k) as i32)).collect::<Vec<_>>().join(" "));
                }
            }
            if c.bad <= 5 {
                // which object rotation fits: angles as they are, negated, transposed, plus one
                let g = |k: u32| rd(obj + k) as i32 as f64;
                let ang = [g(0x14), g(0x18), g(0x1c)];
                let pos = [g(8), g(0x0c), g(0x10)];
                let variants: [(&str, Affine); 6] = [
                    ("R(a)", Affine::new(rotation(ang), pos)),
                    ("R(-a)", Affine::new(rotation(ang.map(|x| -x)), pos)),
                    ("R(a)^T", Affine::new(transpose(rotation(ang)), pos)),
                    ("R(a+1)", Affine::new(rotation(ang.map(|x| x + 1.0)), pos)),
                    ("R(-a-1)", Affine::new(rotation(ang.map(|x| -x - 1.0)), pos)),
                    ("R(a+1)^T", Affine::new(transpose(rotation(ang.map(|x| x + 1.0))), pos)),
                ];
                let errs: Vec<String> = variants
                    .iter()
                    .map(|(name, oa)| {
                        let f = view.after(oa).after(&place);
                        let mut e = 0.0f64;
                        for i in 0..64u32 {
                            let v = vl + 6 * i;
                            if !mem::readable(v, 6) || rd16s(v) == 0x7fff {
                                break;
                            }
                            let p = f.apply([rd16s(v), rd16s(v + 2), rd16s(v + 4)].map(|x| x as f64));
                            for k in 0..3 {
                                e = e.max((p[k] - rd(vp + 12 * i + 4 * k as u32) as i32 as f64).abs());
                            }
                        }
                        format!("{name} {e:.1}")
                    })
                    .collect();
                crate::info!("s1 scene: check: rotation variants: {}", errs.join(", "));
            }
            if c.bad <= 5 {
                crate::info!(
                    "s1 scene: check: object {obj:#x} model {:#x} (+10h {:x}, part +0Ch {:x}, part count {}) vertex {}: scene {:.1?} engine {:?} (object {:x?})",
                    rd(obj),
                    rd(md + 0x10),
                    rd(pd + 0x0c),
                    rd(md + 0x14),
                    worst.3,
                    worst.1,
                    worst.2,
                    (0..8).map(|k| rd(obj + 4 * k)).collect::<Vec<_>>()
                );
            }
        }
        if c.parts % 2000 == 0 || (c.parts == 300 && !c.reported) {
            c.reported = true;
            crate::info!(
                "s1 scene: check: cy during the draw {}, camera {:?}: {} parts, {} vertices, mean error {:.3}, max {:.2}, {} parts over 8 units, {} not world objects",
                rd(m.img.link(a.cy)) as i32,
                (0..6).map(|k| rd(cam + 4 * k) as i32).collect::<Vec<_>>(),
                c.parts,
                c.vertices,
                c.sum_err / c.vertices.max(1) as f64,
                c.max_err,
                c.bad,
                c.skipped
            );
            let n = c.scr.0.max(1) as f64;
            crate::info!(
                "s1 scene: screen check: {} vertices, game - ours mean ({:.2}, {:.2}), game - paper mean ({:.2}, {:.2}), largest |dy| ours {:.1}",
                c.scr.0, c.scr.1[0] / n, c.scr.1[1] / n, c.scr.1[2] / n, c.scr.1[3] / n, c.scr.2
            );
            c.scr = (0, [0.0; 4], 0.0);
            if std::env::var_os("SR_S1_SCENE_CHECK_WINDOW").is_some() {
                (c.vertices, c.sum_err, c.max_err) = (0, 0.0, 0.0);
            }
        }
    });
    HookResult::Resume(tramp)
}

// ---------------------------------------------------------------------------------------------------------------
// The native view under the game's picture (stage 4, STARTH)

/// Palette indices the track textures never use (`SR_S1_SURVEY_DUMP` of the attract track), candidates for the
/// "3D here" key: the one least seen in the game's own pictures before the native view starts.
const KEY_CANDIDATES: [u8; 11] = [175, 184, 185, 186, 187, 188, 189, 190, 200, 201, 202];

#[derive(Default)]
struct Native {
    /// The scene built for `key` (track pointers), waiting for the backend / uploaded.
    built: Option<(u64, SceneData)>,
    /// Diagnostics: the statics' objects and their positions when the scene was built.
    snapshot: Vec<(u32, [i32; 3])>,
    uploaded: Option<u64>,
    failed: bool,
    /// Palette hash at the last world draws and how many in a row it stayed the same.
    pal_hash: u64,
    pal_same: u32,
    /// The camera and sky of the frame being drawn natively (set at its world draw, shown at the next present).
    frame: Option<FrameState>,
    drawing: bool,
    /// Uses of the key candidates in the pictures shown so far, and the key chosen.
    seen: [u64; KEY_CANDIDATES.len()],
    key: Option<u8>,
    sky_texture: Option<u32>,
    frames: u64,
    frames_drawn: u64,
    /// The last native frames drawn, by the tag their picture carries in its first pixel (the game shows a
    /// picture a frame or more after drawing it).
    history: std::collections::VecDeque<(u8, FrameState)>,
    tag: u8,
    tag_misses: u64,
}

#[derive(Clone, Copy, Debug)]
struct FrameState {
    cam: [i32; 6],
    cy: f64,
    view_h: i32,
    ground: u8,
    pitch: i32,
}

static NATIVE: std::sync::Mutex<Option<Native>> = std::sync::Mutex::new(None);

fn with_native<R>(f: impl FnOnce(&mut Native) -> R) -> R {
    let mut g = NATIVE.lock().unwrap();
    f(g.get_or_insert_with(Native::default))
}

fn track_key(m: &Machine, a: &Addrs) -> u64 {
    let (r, t, mt) = (rd(m.img.link(a.rows)), rd(m.img.link(a.models)), rd(m.img.link(a.models + 4)));
    ((r as u64) << 40) ^ ((t as u64) << 20) ^ mt as u64
}

fn palette_hash() -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in crate::vga::palette().iter().flatten() {
        h = (h ^ *c as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The world draw's start: decide whether this frame's world is native, keep its camera; build the scene of a
/// new track once its palette has settled (the race starts with a fade).
fn world_draw(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    let key = track_key(m, a);
    let ph = palette_hash();
    let need_build = with_native(|n| {
        if ph == n.pal_hash {
            n.pal_same += 1;
        } else {
            n.pal_hash = ph;
            n.pal_same = 0;
        }
        !n.failed && n.built.as_ref().map(|b| b.0) != Some(key) && n.pal_same >= 15
    });
    if need_build {
        if let Some(mut b) = build(m) {
            crate::info!("s1 native: scene: {}", b.summary);
            let sky = sky_texture(m, a);
            let st = sky.map(|t| {
                b.scene.textures.push(t);
                b.scene.textures.len() as u32 - 1
            });
            if dots_wanted() {
                DOTS.with(|d| *d.borrow_mut() = Some(b.scene.clone()));
            }
            with_native(|n| {
                n.snapshot = b.objects.iter().map(|&o| (o, [rd(o + 8) as i32, rd(o + 0x0c) as i32, rd(o + 0x10) as i32])).collect();
                n.built = Some((key, b.scene));
                n.sky_texture = st;
            });
        }
    }
    let cam = rd(m.img.link(a.camera));
    let ready = with_native(|n| n.uploaded == Some(key) || ((native_fake() || dots_wanted()) && n.built.as_ref().is_some_and(|b| b.0 == key)));
    let state = (ready && mem::readable(cam, 0x18)).then(|| FrameState {
        cam: [0, 1, 2, 3, 4, 5].map(|k| rd(cam + 4 * k) as i32),
        cy: rd(m.img.link(a.cy)) as i32 as f64,
        view_h: rd(m.img.link(a.view_h)) as i32,
        ground: rd(m.img.link(a.ground)) as u8,
        pitch: rd(m.img.link(a.pitch)) as i32,
    });
    let drawn = with_native(|n| {
        n.drawing = state.is_some() && !dots_wanted();
        if state.is_some() {
            n.frame = state;
            n.frames_drawn += 1;
        }
        n.frames_drawn
    });
    if drawn % 60 == 0 {
        with_native(|n| {
            let (mut moved, mut worst) = (0u32, [0i32; 3]);
            for (o, p) in &n.snapshot {
                let now = [rd(o + 8) as i32, rd(o + 0x0c) as i32, rd(o + 0x10) as i32];
                if now != *p {
                    moved += 1;
                    if (now[1] - p[1]).abs() >= worst[1].abs() {
                        worst = [now[0] - p[0], now[1] - p[1], now[2] - p[2]];
                    }
                }
            }
            crate::debug!("s1 native: drawn {drawn}: {moved} of {} statics moved since the build (largest y change {worst:?})", n.snapshot.len());
        });
    }
    if let Some(fs) = state.filter(|_| drawn % 30 == 0) {
        crate::debug!("s1 native: drawn {drawn}: cy {} view_h {} pitch {} ground {} cam {:?}", fs.cy, fs.view_h, fs.pitch, fs.ground, fs.cam);
    }
    // SR_S1_NATIVE_RAW=<frame>,<dir> (diagnostics): the picture's indices (the frame before) and the palette
    if state.is_some() {
        if let Ok(v) = std::env::var("SR_S1_NATIVE_RAW") {
            if let Some((f, dir)) = v.split_once(',') {
                if f.parse::<u64>().ok() == Some(drawn) {
                    if let Some((w, h, px)) = crate::vga::picture() {
                        let pal: Vec<u8> = crate::vga::palette().iter().flatten().copied().collect();
                        let _ = std::fs::write(format!("{dir}\\raw_{w}x{h}.bin"), &px);
                        let _ = std::fs::write(format!("{dir}\\raw_palette.bin"), &pal);
                        crate::info!("s1 native: raw picture at native frame {drawn} written");
                    }
                }
            }
        }
    }
    HookResult::Resume(tramp)
}

/// The sky: under the native view the back buffer is filled with the key instead (the view's rows), so that
/// only what the game draws over it (cars, smoke, the HUD) covers the native picture.
fn sky(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    let Some((k, tag)) = with_native(|n| {
        if !n.drawing {
            return None;
        }
        let k = n.key.unwrap_or(KEY_CANDIDATES[0]);
        // the frame's tag (never the key), kept with its camera
        n.tag = n.tag.wrapping_add(1);
        if n.tag == k {
            n.tag = n.tag.wrapping_add(1);
        }
        let fs = n.frame?;
        n.history.push_back((n.tag, fs));
        while n.history.len() > 8 {
            n.history.pop_front();
        }
        Some((k, n.tag))
    }) else {
        return HookResult::Resume(tramp);
    };
    let back = rd(m.img.link(a.back));
    let rows = (rd(m.img.link(a.view_h)) as i32 + 1).clamp(0, a.height as i32) as u32;
    let n = a.width * rows;
    if mem::readable(back, n) {
        let b = unsafe { mem::slice_mut(back, n) };
        b.fill(k);
        b[0] = tag;
    }
    HookResult::Return(0)
}

/// The cells' collection: none under the native view (the moving objects are still collected after it).
fn cells(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    if !with_native(|n| n.drawing) {
        return HookResult::Resume(tramp);
    }
    f.edi = m.img.link(a.list);
    unsafe { mem::wr32(m.img.link(a.count), 0) };
    HookResult::Return(0)
}

/// The sky picture (512 x 256 indices) as a texture.
fn sky_texture(m: &Machine, a: &Addrs) -> Option<TextureData> {
    let p = rd(m.img.link(a.sky_pic));
    if !mem::readable(p, 512 * 256) {
        return None;
    }
    let px = unsafe { mem::slice(p, 512 * 256) }.to_vec();
    Some(TextureData { width: 512, height: 256, format: TexFormat::Indexed8 { palette: palette() }, pixels: px, mipmaps: Mipmaps::None, key: None })
}

/// At every shown frame (`vga::frame`): upload a new scene, draw the native view of the frame the picture
/// shows, and give the key its pixels carry where the world goes.
fn underlay(b: &mut dyn crate::glide::Backend, size: (u32, u32), pixels: &mut [u8]) -> Option<u8> {
    let a = addrs()?;
    let mut g = NATIVE.lock().unwrap();
    let n = g.get_or_insert_with(Native::default);
    if n.key.is_none() {
        for (c, k) in n.seen.iter_mut().zip(KEY_CANDIDATES) {
            *c += pixels.iter().filter(|&&i| i == k).count() as u64;
        }
    }
    if let Some((key, scene)) = &n.built {
        if n.uploaded != Some(*key) && !n.failed && !native_fake() {
            match b.native_scene(scene) {
                Ok(()) => {
                    n.uploaded = Some(*key);
                    if n.key.is_none() {
                        let i = (0..KEY_CANDIDATES.len()).min_by_key(|&i| n.seen[i]).unwrap();
                        n.key = Some(KEY_CANDIDATES[i]);
                        crate::info!("s1 native: key index {} (seen {} times before)", KEY_CANDIDATES[i], n.seen[i]);
                    }
                }
                Err(e) => {
                    crate::warn!("s1 native: the renderer refused the scene: {e}");
                    n.failed = true;
                }
            }
        }
    }
    if native_fake() && n.key.is_none() && n.built.is_some() {
        n.key = Some(KEY_CANDIDATES[0]);
    }
    // the camera of the frame this picture shows: by the tag in its first pixel (then hidden), else the last
    let latest = n.frame.take();
    if size != (a.width, a.height) || n.history.is_empty() {
        return None;
    }
    let tag = pixels[0];
    let fs = match n.history.iter().rev().find(|h| h.0 == tag) {
        Some(h) => h.1,
        None => {
            n.tag_misses += 1;
            latest.unwrap_or(n.history.back().unwrap().1)
        }
    };
    if let Some(k) = n.key {
        pixels[0] = k;
    }
    let fd = frame_data(a, &fs, n.sky_texture, &crate::vga::palette());
    n.frames += 1;
    if !native_fake() {
        if let Err(e) = b.native_frame(&fd).and_then(|_| b.native_view(&fd, 0).map(|_| ())) {
            crate::warn!("s1 native: {e}");
            return None;
        }
    }
    // diagnostics (SR_S1_CPU_PICTURES): now and then the same view drawn on the CPU from the uploaded scene
    // (logs\cpu_<frame>.ppm)
    if n.frames % 300 == 150 && n.frames <= 300 * 30 && !native_fake() && std::env::var_os("SR_S1_CPU_PICTURES").is_some() {
        if let Some((_, scene)) = &n.built {
            let (w, h) = (a.width as usize, a.height as usize);
            let mut buf = vec![0u8; w * h];
            cpu_render(scene, &fd.views[0].camera, &mut buf, w, h);
            let dac = crate::vga::palette();
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for &i in &buf {
                out.extend(dac[i as usize].map(|v| ((v as u32 & 63) << 2 | (v as u32 & 63) >> 4) as u8));
            }
            let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("logs"))).unwrap_or_else(|| "logs".into());
            let path = dir.join(format!("cpu_{}.ppm", n.frames));
            let _ = std::fs::write(&path, &out);
            let path = path.display();
            crate::info!("s1 native: CPU picture of frame {} (camera {:?}) written to {path}", n.frames, fs.cam);
        }
    }
    if n.frames == 1 || n.frames % 600 == 0 {
        crate::debug!("s1 native: frame {}: camera {:?}, tag {tag} (behind by {:?}), {} pictures without a tag", n.frames, fs.cam, n.history.iter().rev().position(|h| h.0 == tag), n.tag_misses);
    }
    n.key
}

/// The view of a frame: the engine's camera (angles plus one unit, see `camera_view`), the eye `EYE` behind it,
/// STARTH's projection; the sky as `83ca8` draws it.
fn frame_data(a: &Addrs, fs: &FrameState, sky_tex: Option<u32>, dac: &[[u8; 3]; 256]) -> crate::native::scene::FrameData {
    use crate::native::scene::{Camera, FrameData, Projection, Sky, View};
    let c = fs.cam.map(|v| v as f64);
    let r = rotation([c[0] + 1.0, c[1] + 1.0, c[2] + 1.0]);
    let pos = [0, 1, 2].map(|i| c[3 + i] + EYE * r[i][2]);
    let mut rot = [0f32; 9];
    for k in 0..3 {
        for i in 0..3 {
            rot[k * 3 + i] = -r[i][k] as f32;
        }
    }
    let k = a.stretch;
    let proj = Projection {
        center: [a.centre as f32, (fs.cy * k) as f32],
        scale: [a.focal as f32, (a.focal * k) as f32],
        near: EYE as f32,
        far: 60000.0,
    };
    let rgb = |i: u8| {
        let e = |v: u8| ((v as u32 & 63) << 2) | ((v as u32 & 63) >> 4);
        let d = dac[i as usize];
        (e(d[0]) << 16) | (e(d[1]) << 8) | e(d[2])
    };
    // 83ca8: horizon h = q14 / 128 + cy + 40 - 512 + 2; screen rows 0..n show sky rows |h| / 2 + y / 2
    let h = (fs.pitch as f64 / 128.0).trunc() + fs.cy + 40.0 - 510.0;
    let hh = fs.view_h as f64;
    let rows = if h < 0.0 { (512.0 + h).min(hh) } else { 512.0f64.min(hh - h) }.max(0.0);
    let t0 = (h.abs() / 2.0).floor();
    let s0 = ((2047 - fs.cam[1]) >> 1).rem_euclid(512) as f64;
    let sky = sky_tex.map(|t| Sky {
        texture: t,
        // the renderer takes s, t in 1/256 of the texture: the picture is 512 x 256
        s: [(s0 / 2.0) as f32, ((s0 + 320.0) / 2.0) as f32],
        t: [t0 as f32, (t0 + rows / 2.0) as f32],
        horizon: (rows * k) as f32,
        ground: Some(rgb(fs.ground)),
        axes: None,
    });
    let view = View {
        camera: Camera { pos, rot, proj },
        viewport: [0.0, 0.0, a.width as f32, a.height as f32],
        mirror: false,
        clear: Some([0, 0, 0, 255]),
        fog: None,
        sky,
    };
    FrameData { views: vec![view], ..Default::default() }
}

/// The rasteriser's dispatch loop (`843b0`, STARTH; ebx = the polygon's material word): under the native view
/// polygons of the types in `SR_S1_NATIVE_SKIP` (hex, comma separated; default E0h, the shadows) are skipped.
/// `SR_S1_NATIVE_TYPES` (diagnostics): the material words and types drawn, logged every 3000 polygons.
fn poly_types(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    thread_local! { static SEEN: std::cell::RefCell<(u32, BTreeMap<(u32, u32), u32>)> = std::cell::RefCell::new((0, BTreeMap::new())); }
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    let mt = rd(m.img.link(a.models + 4));
    let w = f.ebx & !0xf;
    let ty = if mem::readable(mt + w, 16) { rd(mt + w) } else { u32::MAX };
    static SKIP: OnceLock<Vec<u32>> = OnceLock::new();
    let skip = SKIP.get_or_init(|| {
        std::env::var("SR_S1_NATIVE_SKIP").unwrap_or_else(|_| "e0".into()).split(',').filter_map(|t| u32::from_str_radix(t.trim(), 16).ok()).collect()
    });
    if skip.contains(&ty) && with_native(|n| n.drawing) {
        // the loop's next polygon (`843cd`), this one's pointer consumed
        f.esi += 4;
        return HookResult::Resume(m.img.link(0x843cd));
    }
    if std::env::var_os("SR_S1_NATIVE_TYPES").is_none() {
        return HookResult::Resume(tramp);
    }
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        s.0 += 1;
        *s.1.entry((ty, w)).or_default() += 1;
        if s.0 % 3000 == 0 {
            let v: Vec<String> = s.1.iter().map(|((t, w), n)| format!("{t:x}/{w:x}:{n}")).collect();
            crate::info!("s1 native: types drawn (type/word:count): {}", v.join(" "));
            s.1.clear();
        }
    });
    HookResult::Resume(tramp)
}

thread_local! { static DOTS: std::cell::RefCell<Option<SceneData>> = const { std::cell::RefCell::new(None) }; }

/// After the world draw (`1fffc`, STARTH): every 7th vertex of the statics within 20 000 units, projected as the
/// native view would, as a white dot in the back buffer.
/// Diagnostics (`SR_S1_CPU_RENDER`): the scene drawn on the CPU with the native view's camera and projection into
/// the back buffer (palette indices, depth-tested, perspective-correct texels), replacing the game's world.
fn cpu_render(sc: &SceneData, cam: &crate::native::scene::Camera, buf: &mut [u8], w: usize, h: usize) {
    use crate::native::scene::Transparency;
    buf[..w * h].fill(0);
    let mut zb = vec![f32::INFINITY; w * h];
    let r = &cam.rot;
    for inst in &sc.statics {
        let Some(mesh) = sc.meshes.get(inst.mesh as usize) else { continue };
        for range in &mesh.ranges {
            let Some(mat) = sc.materials.get(range.material as usize) else { continue };
            let Some(tex) = mat.texture.and_then(|t| sc.textures.get(t as usize)) else { continue };
            let keyed = matches!(mat.transparency, Transparency::ChromaKey { .. });
            let idx = &mesh.indices[range.indices.start as usize..range.indices.end as usize];
            for t in idx.chunks_exact(3) {
                let vs = [t[0], t[1], t[2]].map(|i| {
                    let v = &mesh.vertices[i as usize];
                    let p = inst.transform.apply(v.pos);
                    let d = [0, 1, 2].map(|k| p[k] - cam.pos[k]);
                    let e = [0, 1, 2].map(|k| r[k * 3] as f64 * d[0] + r[k * 3 + 1] as f64 * d[1] + r[k * 3 + 2] as f64 * d[2]);
                    (e, v.uv)
                });
                if vs.iter().any(|(e, _)| e[2] < cam.proj.near as f64 || e[2] > cam.proj.far as f64) {
                    continue;
                }
                let sp = vs.map(|(e, uv)| {
                    let iz = 1.0 / e[2];
                    (cam.proj.center[0] as f64 + cam.proj.scale[0] as f64 * e[0] * iz, cam.proj.center[1] as f64 + cam.proj.scale[1] as f64 * e[1] * iz, iz, uv[0] as f64 * iz, uv[1] as f64 * iz)
                });
                let area = (sp[1].0 - sp[0].0) * (sp[2].1 - sp[0].1) - (sp[2].0 - sp[0].0) * (sp[1].1 - sp[0].1);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = sp.iter().map(|p| p.0).fold(f64::MAX, f64::min).floor().max(0.0) as usize;
                let x1 = sp.iter().map(|p| p.0).fold(f64::MIN, f64::max).ceil().min(w as f64 - 1.0);
                let y0 = sp.iter().map(|p| p.1).fold(f64::MAX, f64::min).floor().max(0.0) as usize;
                let y1 = sp.iter().map(|p| p.1).fold(f64::MIN, f64::max).ceil().min(h as f64 - 1.0);
                if x1 < 0.0 || y1 < 0.0 {
                    continue;
                }
                for y in y0..=y1 as usize {
                    for x in x0..=x1 as usize {
                        let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                        let b0 = ((sp[1].0 - px) * (sp[2].1 - py) - (sp[2].0 - px) * (sp[1].1 - py)) / area;
                        let b1 = ((sp[2].0 - px) * (sp[0].1 - py) - (sp[0].0 - px) * (sp[2].1 - py)) / area;
                        let b2 = 1.0 - b0 - b1;
                        if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                            continue;
                        }
                        let iz = b0 * sp[0].2 + b1 * sp[1].2 + b2 * sp[2].2;
                        let z = (1.0 / iz) as f32;
                        if z >= zb[y * w + x] {
                            continue;
                        }
                        let u = (b0 * sp[0].3 + b1 * sp[1].3 + b2 * sp[2].3) / iz;
                        let v = (b0 * sp[0].4 + b1 * sp[1].4 + b2 * sp[2].4) / iz;
                        let tu = ((u * tex.width as f64).floor() as i64).rem_euclid(tex.width as i64) as usize;
                        let tv = ((v * tex.height as f64).floor() as i64).rem_euclid(tex.height as i64) as usize;
                        let c = tex.pixels[tv * tex.width as usize + tu];
                        if keyed && c == 0 {
                            continue;
                        }
                        zb[y * w + x] = z;
                        buf[y * w + x] = c;
                    }
                }
            }
        }
    }
}

static CY_SEEN: std::sync::Mutex<(i32, i32, u32)> = std::sync::Mutex::new((i32::MAX, i32::MIN, 0));

fn cy_probe(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some(a) = addrs() {
        let cy = rd(m.img.link(a.cy)) as i32;
        let mut g = CY_SEEN.lock().unwrap();
        *g = (g.0.min(cy), g.1.max(cy), g.2 + 1);
    }
    HookResult::Resume(tramp)
}

fn dots(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let Some(a) = addrs() else { return HookResult::Resume(tramp) };
    let Some(fs) = with_native(|n| n.frame.take()) else { return HookResult::Resume(tramp) };
    if !(1900..=2020).contains(&fs.cam[0]) {
        return HookResult::Resume(tramp);
    }
    let fd = frame_data(a, &fs, None, &crate::vga::palette());
    let cam = fd.views[0].camera;
    let back = rd(m.img.link(a.back));
    if !mem::readable(back, a.width * a.height) {
        return HookResult::Resume(tramp);
    }
    let buf = unsafe { mem::slice_mut(back, a.width * a.height) };
    {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 60 == 0 {
            let t = m.img.link(0x4badc);
            let tab: Vec<String> = [0i32, -100, -500, -1000, -4000].iter().map(|z| format!("{z}:{}", rd(t.wrapping_add((4 * z) as u32)) as i32)).collect();
            let c = rd(m.img.link(a.camera));
            let now: Vec<i32> = (0..6).map(|k| rd(c + 4 * k) as i32).collect();
            let seen = std::mem::replace(&mut *CY_SEEN.lock().unwrap(), (i32::MAX, i32::MIN, 0));
            crate::info!("s1 wire: cy during the draws {seen:?}");
            crate::info!("s1 wire: cy now {} (frame {}), pitch now {}, recip {}; camera {c:#x} now {now:?}, at world start {:?}", rd(m.img.link(a.cy)) as i32, fs.cy, rd(m.img.link(a.pitch)) as i32, tab.join(" "), fs.cam);
        }
    }
    if std::env::var_os("SR_S1_CPU_RENDER").is_some() {
        // into a file of its own: in the back buffer the game's polygons would paint over it
        static K: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let k = K.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if k % 200 == 100 {
            DOTS.with(|d| {
                if let Some(sc) = d.borrow().as_ref() {
                    let (w, h) = (a.width as usize, a.height as usize);
                    let mut own = vec![0u8; w * h];
                    cpu_render(sc, &cam, &mut own, w, h);
                    let dac = crate::vga::palette();
                    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                    for &i in &own {
                        out.extend(dac[i as usize].map(|v| ((v as u32 & 63) << 2 | (v as u32 & 63) >> 4) as u8));
                    }
                    // (not current_exe: in a hook fs is the game's, and it reads the PEB through fs)
                    let dir = std::path::PathBuf::from(std::env::var_os("SR_S1_CPU_RENDER").unwrap_or_default());
                    let path = dir.join(format!("wcpu_{k}.ppm"));
                    let _ = std::fs::write(&path, &out);
                    crate::info!("s1 wire: CPU picture {k} (camera {:?}, cy {}) written to {}", fs.cam, fs.cy, path.display());
                }
            });
        }
        return HookResult::Resume(tramp);
    }
    DOTS.with(|d| {
        let d = d.borrow();
        let Some(sc) = d.as_ref() else { return };
        for inst in &sc.statics {
            let o = inst.transform.origin;
            if (0..3).map(|k| (o[k] - cam.pos[k]).powi(2)).sum::<f64>() > 2.0e4f64.powi(2) {
                continue;
            }
            let mesh = &sc.meshes[inst.mesh as usize];
            let r = &cam.rot;
            let view = |i: u32| {
                let w = inst.transform.apply(mesh.vertices[i as usize].pos);
                let d = [0, 1, 2].map(|k| w[k] - cam.pos[k]);
                [0, 1, 2].map(|k| (r[k * 3] as f64 * d[0] + r[k * 3 + 1] as f64 * d[1] + r[k * 3 + 2] as f64 * d[2]) as f32)
            };
            // wireframe: each triangle edge with both ends in front of the near plane
            for t in mesh.indices.chunks_exact(3) {
                let v = [view(t[0]), view(t[1]), view(t[2])];
                let far: f32 = std::env::var("SR_S1_WIRE_FAR").ok().and_then(|v| v.parse().ok()).unwrap_or(1e9);
                if v.iter().any(|p| p[2] < cam.proj.near || p[2] > far) {
                    continue;
                }
                let s = v.map(|p| cam.proj.project(p).unwrap());
                for e in 0..3 {
                    let (p, q) = (s[e], s[(e + 1) % 3]);
                    let n = ((q[0] - p[0]).abs().max((q[1] - p[1]).abs()).ceil() as i32).clamp(1, 2000);
                    for k in 0..=n {
                        let f = k as f32 / n as f32;
                        let (x, y) = ((p[0] + (q[0] - p[0]) * f).round() as i32, (p[1] + (q[1] - p[1]) * f).round() as i32);
                        if x >= 0 && y >= 0 && (x as u32) < a.width && y < fs.view_h {
                            buf[(y as u32 * a.width + x as u32) as usize] = 255;
                        }
                    }
                }
            }
        }
    });
    HookResult::Resume(tramp)
}

/// `SR_S1_NATIVE=fake` (headless, no renderer): at each shown frame, which drawn frame the picture carries
/// (by its tag), logged every 300 pictures.
pub fn fake_present() {
    if !native_fake() {
        return;
    }
    let Some((_, _, px)) = crate::vga::picture() else { return };
    with_native(|n| {
        if n.history.is_empty() {
            return;
        }
        n.frames += 1;
        let behind = n.history.iter().rev().position(|h| h.0 == px[0]);
        if behind.is_none() {
            n.tag_misses += 1;
        }
        if n.frames % 300 == 0 {
            crate::info!("s1 native (fake): picture {} shows the drawn frame {behind:?} before the last, {} without a tag", n.frames, n.tag_misses);
        }
    });
}
