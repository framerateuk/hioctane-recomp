//! Stage 4: Hi-Octane's world for the native renderer (`sr_scene`), read from the game's memory.
//!
//! The engine is Magic Carpet's (Retrodeck `games/windows/Hi Octane Recomp/PLAN.md`, "Stage 3 survey"). The level
//! (`[b92f8]`) holds a grid of 256 columns x 160 rows of 12-byte cells at +62C8Ch: +0 the shade of the cell's corner
//! (8.8: level 32 is the texel as it is, lower levels go toward the fog colour, higher ones toward black, through the
//! shade table at `155cf8`), +2 the corner's height, +4 the cell's tile (`[dc660 + 4 n]`: 64 x 64 texels, rows of 256
//! bytes) or, negative, a special cell (a 1Ah-byte record at level + 17EDCh: +0 a mask of stacked blocks, +2 the
//! ground's tile, +6 a part per block, 16-byte records at level + 1E6DCh: tiles of the four sides, top and bottom,
//! orientations), +0Ah high nibble the tile's orientation (an entry of the UV table at `a8d84`: (u, v) of the four
//! corners). A cell's quad spans corners (c, r) to (c + 1, r + 1); a block at level L stands L cells (800h) above the
//! corners' heights. The engine draws them row by row around the camera (`26b40`: `200a0` the row's corners,
//! `22060` its cells: `21c00` a ground or top quad, `21d60` / `21e20` / `21ee0` / `21fa0` the walls, `21cb0` a
//! bottom), each quad split in two by (column + row) parity, shaded per corner (type-0 records: Gouraud), the shade
//! fading to 0 (the fog colour) between `[1183c4]` and `[1183bc]` of view distance. The grid changes in the race
//! (moving cells' heights, the shades under lights), so the world is built at every drawn frame, as the engine does:
//! the cells around the camera as one frame mesh; the scene holds the tiles (and the sky) of the track.
//!
//! Units here are the engine's: a cell is 800h wide (256 world units x 8), heights x 8; the scene's x is the column
//! (2048 c), y the height (8 h), z minus the row (-2048 r). The engine's view is its Q14 matrix at `118390` applied
//! to (point - camera) (camera words at `1183e8`: x, y, height), projected by the focal length `[a8c50]` about the
//! view's centre with y up.
//!
//! `SR_HIO_NATIVE=1`: the world through the native renderer, the game's picture (cars, effects, HUD) over it: the
//! game fills its view with a key index where it would draw its sky and skips every cell's ground and blocks (its
//! objects are still collected and drawn). `SR_HIO_NATIVE=fake` (diagnostics, headless): the game draws as usual;
//! `SR_HIO_CPU=DIR,FRAME[,FRAME...]` writes, at those shown frames, the game's picture and the
//! scene drawn on the CPU with the same camera (`gameN.ppm`, `cpuN.ppm`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;
use crate::miles;
use crate::native::scene::{Blend, Camera, Combine, Fog, FrameData, FrameMesh, Material, Mesh, MeshRange, Mipmaps, Projection, SceneData, Sky, TexFormat, TextureData, Transparency, Vertex, View, Wrap};

// link addresses
const LEVEL: u32 = 0xb92f8;
const TILES: u32 = 0xdc660;
const UV: u32 = 0xa8d84;
const TOP_TURN: u32 = 0xa8c5c;
const UNDER_TURN: u32 = 0xa8c9c;
const SIDES: u32 = 0xa8d5c;
const SHADES: u32 = 0x155cf8;
const MATRIX: u32 = 0x118390;
const CAM: u32 = 0x1183e8;
const CENTRE: u32 = 0x1183b4;
const FOCAL: u32 = 0xa8c50;
const FAR: u32 = 0x1183bc;
const FADE: u32 = 0x1183c4;
/// The shade's fade with distance (`20fa0`): between `[FADE]` and `[FAR]`, shade x (`[FADE_TO]` - d) / `[FADE_DIV]`.
const FADE_TO: u32 = 0x1183c0;
const FADE_DIV: u32 = 0x1183cc;
const VIEW_CELLS: u32 = 0xa8c4c;
const BUF: u32 = 0xb3ae4;
const PITCH: u32 = 0xb3af0;
const WIDTH: u32 = 0xb3af4;
const HEIGHT: u32 = 0xb3af8;
const SKY_ON: u32 = 0xbbc96;
const SKY_PIC: u32 = 0x10eb10;
const YAW: u32 = 0x10ec70;
const ROLL: u32 = 0x10ec74;
const SIN: u32 = 0xa9184;
const COS: u32 = 0xa9984;
/// In `26b40`: the sky's test (`mov ebp, [bbc96]`; eax = the pitch, not yet stored) and the code after the sky.
const SKY_AT: u32 = 0x26c6b;
const SKY_DONE: u32 = 0x26cca;
/// In `22060`: after a cell's objects are collected (`mov al, [esi+0Ah]`), and the next cell.
const CELL_AT: u32 = 0x22143;
const CELL_NEXT: u32 = 0x22208;

// offsets in the level
const GRID: u32 = 0x62c8c;
const SPECIALS: u32 = 0x17edc;
const PARTS: u32 = 0x1e6dc;

const COLS: i32 = 256;
const ROWS: i32 = 160;
const CELL: f64 = 2048.0;
const LIFT: f64 = 8.0;
/// Cells drawn around the camera's beyond the view distance.
const MARGIN: i32 = 4;

// the models (`31920`: a mesh drawn with a matrix)
/// In `31920` after the mesh's vertices are in `138da0` (object space), before its faces: [esp] the mesh, [esp+10h]
/// the per-vertex light (8 bytes, +6 the shade), [esp+2Ch] the draw (+0Ah its matrix, +0Eh bit 0 lit).
const MESH_FACES: u32 = 0x31a74;
const MESH_DONE: u32 = 0x31f92;
const MODEL_VERTS: u32 = 0x138da0;
/// The model's position in the view (`20ad0` adds it after the matrix).
const MODEL_POS: u32 = 0x10ec90;
const MODEL_TEX: &str = "OBJECTS\\DATA\\TEX0-0.DAT";
const MODEL_TAB: &str = "OBJECTS\\DATA\\TEX0-0.TAB";

// the sprites (`46220`: a sprite blit; called for sprite records by `47ad0`, for shadows by `484c0`)
const SPRITE_REC: u32 = 0x47ad0;
const SHADOW_REC: u32 = 0x484c0;
const BLIT: u32 = 0x46220;
/// Return addresses of the two calls of `46220`.
const BLIT_FROM_SPRITE: u32 = 0x484ad;
const BLIT_FROM_SHADOW: u32 = 0x4867b;
const SPR_SRC: u32 = 0x155cc8;
const SPR_PITCH: u32 = 0x155cbc;
const SPR_SRC_W: u32 = 0x155cc0;
const SPR_SRC_H: u32 = 0x155cc4;
const SPR_X: u32 = 0x155cb0;
const SPR_Y: u32 = 0x155cb4;
const SPR_W: u32 = 0x155ca8;
const SPR_H: u32 = 0x155cac;
const SPR_UPRIGHT: u32 = 0x155c9c;
const SPR_VARIANT: u32 = 0x155ccc;
const SPR_SHADE: u32 = 0x155cb8;
/// The view's roll for sprites: sine, cosine (16.16).
const SPR_SIN: u32 = 0x155c5c;
const SPR_COS: u32 = 0x155c60;
/// The game's blend table: `[a << 8 | b]` is the colour of a over b.
const GHOST: u32 = 0x159cf8;
/// The sprites' atlas (index and alpha texels).
const ATLAS_W: u32 = 1024;
const ATLAS_H: u32 = 512;

fn rd(a: u32) -> u32 {
    unsafe { mem::rd32(a) }
}
fn rd16(a: u32) -> u32 {
    (unsafe { mem::rd16(a) }) as u32
}
fn rd16s(a: u32) -> i32 {
    (unsafe { mem::rd16(a) }) as i16 as i32
}
fn rd8(a: u32) -> u32 {
    (unsafe { mem::rd8(a) }) as u32
}

fn mode() -> Option<&'static str> {
    static M: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::env::var("SR_HIO_NATIVE").ok().filter(|v| v != "0")).as_deref()
}
fn fake() -> bool {
    mode() == Some("fake")
}
/// `SR_HIO_NATIVE=skip` (diagnostics, headless): the game fills its view with the key and skips its world as under
/// the native view, with no renderer (its pictures show what it still draws).
fn skip() -> bool {
    mode() == Some("skip")
}
const SKIP_KEY: u8 = 254;

pub fn install(m: &mut Machine) -> Result<(), String> {
    let Some(md) = mode() else { return Ok(()) };
    m.install_observer("hio native: sky (the key under the native view)", SKY_AT, sky)?;
    if !skip() {
        m.install_observer("hio native: a model's faces (native, skipped under the native view)", MESH_FACES, model)?;
        m.install_observer("hio native: a sprite record (its depth)", SPRITE_REC, sprite_rec)?;
        m.install_observer("hio native: a shadow record (its depth)", SHADOW_REC, shadow_rec)?;
        m.install_observer("hio native: a sprite (native, skipped under the native view)", BLIT, blit)?;
    }
    if !fake() {
        m.install_observer("hio native: a cell's ground and blocks (skipped under the native view)", CELL_AT, cell)?;
        if !skip() {
            crate::vga::set_underlay(underlay);
        }
    }
    crate::info!("hio native: on ({md})");
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The scene

struct Level {
    base: u32,
}

impl Level {
    fn cell(&self, c: i32, r: i32) -> u32 {
        if (0..ROWS).contains(&r) { self.base + GRID + 12 * (((r as u32) << 8) | (c & 255) as u32) } else { self.base + GRID }
    }
    fn height(&self, c: i32, r: i32) -> f64 {
        rd16s(self.cell(c, r) + 2) as f64
    }
    fn shade(&self, c: i32, r: i32) -> u32 {
        rd16(self.cell(c, r))
    }
    fn tile(&self, c: i32, r: i32) -> i32 {
        rd16s(self.cell(c, r) + 4)
    }
    fn turn(&self, c: i32, r: i32) -> u32 {
        rd8(self.cell(c, r) + 0x0a) >> 4
    }
    fn special(&self, n: i32) -> u32 {
        self.base + SPECIALS + 0x1a * n as u32
    }
    /// The cell's blocks (bit L: a block at level L), 0 for a plain cell.
    fn mask(&self, c: i32, r: i32) -> u32 {
        let t = self.tile(c, r);
        if t < 0 { rd16(self.special(-t)) } else { 0 }
    }
}

/// The (u, v) of the four corners (0..1) of each entry of the UV table (entries 0..15 the cells' and tops',
/// 8..15 also the bottoms'; up to 32 as the tables could index).
fn uv_entries(m: &Machine) -> Vec<[[f32; 2]; 4]> {
    (0..32u32)
        .map(|e| {
            let at = m.img.link(UV) + 64 * e;
            std::array::from_fn(|i| {
                let q = |k: u32| (rd(at + 8 * i as u32 + k) as i32).clamp(0, 0x40_0000) as f32 / 4_194_304.0;
                [q(0), q(4)]
            })
        })
        .collect()
}

/// 0x00RRGGBB of the DAC's 6-bit values.
fn palette() -> Box<[u32; 256]> {
    let dac = crate::vga::palette();
    let mut p = Box::new([0u32; 256]);
    for (o, c) in p.iter_mut().zip(dac.iter()) {
        let e = |v: u8| ((v as u32 & 63) << 2) | ((v as u32 & 63) >> 4);
        *o = (e(c[0]) << 16) | (e(c[1]) << 8) | e(c[2]);
    }
    p
}

/// The view a frame's corners are shaded for: the engine's Q14 matrix, the camera (scene units) and its fade
/// (`[1183c4]`, `[1183bc]`, `[1183c0]`, `[1183cc]`).
#[derive(Clone, Copy, Debug)]
struct ShadeView {
    matrix: [i32; 9],
    cam: [f64; 3],
    fade: [i64; 4],
}

struct Builder<'a> {
    m: &'a Machine,
    lv: Level,
    view: ShadeView,
    uv: &'a [[[f32; 2]; 4]],
    origin: [f64; 3],
    /// Per tile: vertices and indices.
    tiles: BTreeMap<u32, (Vec<Vertex>, Vec<u32>)>,
    faces: u32,
}

impl Builder<'_> {
    /// A corner's position (scene units) at block level `l` and its shade word.
    fn corner(&self, c: i32, r: i32, l: u32) -> ([f64; 3], u32) {
        ([CELL * c as f64, LIFT * self.lv.height(c, r) + CELL * l as f64, -CELL * r as f64], self.lv.shade(c, r))
    }

    /// A corner's vertex colour: its shade (16.16 row of the shade table) faded with distance as `20fa0` does,
    /// d = z + (|x| + |y|) / 4 in the view; the row x 4 in each byte (`Combine::Lookup`).
    fn colour(&self, p: [f64; 3], shade: u32) -> [u8; 4] {
        let v = &self.view;
        let d = [p[0] - v.cam[0], p[1] - v.cam[1], p[2] - v.cam[2]];
        let e: [f64; 3] = std::array::from_fn(|k| (0..3).map(|j| v.matrix[3 * k + j] as f64 * d[j]).sum::<f64>() / 16384.0);
        let dist = (e[2] + (e[0].abs() + e[1].abs()) / 4.0).floor() as i64;
        let s = shade as u16 as i16 as i64;
        let [near, far, to, div] = v.fade;
        let val = if dist <= near {
            s << 8
        } else if dist >= far {
            0x8000
        } else {
            s * (to - dist) / div.max(1) + 0x8000
        };
        let r = (val >> 14).clamp(0, 255) as u8;
        [r, r, r, 255]
    }

    /// A quad P0..P3 (the engine's order: UV rows 0..3 of `entry`), split as the engine does: odd parity along
    /// P0-P2, even along P1-P3.
    fn quad(&mut self, cell: (i32, i32), p: [([f64; 3], u32); 4], tile: u32, entry: u32) {
        if tile > 255 {
            return;
        }
        let uv = self.uv[(entry as usize).min(self.uv.len() - 1)];
        let origin = self.origin;
        let odd = (cell.0 + cell.1) & 1 == 1;
        let cols: [[u8; 4]; 4] = std::array::from_fn(|i| self.colour(p[i].0, p[i].1));
        let (vs, is) = self.tiles.entry(tile).or_default();
        let base = vs.len() as u32;
        for i in 0..4 {
            let q = p[i].0;
            vs.push(Vertex { pos: [(q[0] - origin[0]) as f32, (q[1] - origin[1]) as f32, (q[2] - origin[2]) as f32], normal: [0.0; 3], uv: uv[i], color: cols[i] });
        }
        let tri: [u32; 6] = if odd { [0, 1, 2, 2, 3, 0] } else { [3, 0, 1, 1, 2, 3] };
        is.extend(tri.iter().map(|&k| base + k));
        self.faces += 1;
    }

    fn cell(&mut self, c: i32, r: i32) {
        let t = self.lv.tile(c, r);
        let turn = self.lv.turn(c, r);
        let flat = |b: &Self, l: u32| [b.corner(c, r, l), b.corner(c + 1, r, l), b.corner(c + 1, r + 1, l), b.corner(c, r + 1, l)];
        if t >= 0 {
            let q = flat(self, 0);
            self.quad((c, r), q, t as u32, turn);
            return;
        }
        let rec = self.lv.special(-t);
        let mask = rd16(rec);
        if mask & 1 == 0 {
            let q = flat(self, 0);
            self.quad((c, r), q, rd16s(rec + 2) as u32, turn);
        }
        let sides: [u32; 5] = std::array::from_fn(|k| rd8(self.m.img.link(SIDES) + k as u32));
        let near = [self.lv.mask(c, r - 1), self.lv.mask(c, r + 1), self.lv.mask(c - 1, r), self.lv.mask(c + 1, r)];
        for l in 0..16u32 {
            let bit = 1u32 << l;
            if bit > mask {
                break;
            }
            if mask & bit == 0 {
                continue;
            }
            let part = self.lv.base + PARTS + 16 * (rd16s(rec + 6 + 2 * l) as u32 & 0xffff);
            let pb = |k: u32| rd8(part + k);
            if near[0] & bit == 0 {
                let q = [self.corner(c + 1, r, l + 1), self.corner(c, r, l + 1), self.corner(c, r, l), self.corner(c + 1, r, l)];
                self.quad((c, r), q, pb(sides[0]), sides[4] / 8);
            }
            if near[1] & bit == 0 {
                let q = [self.corner(c, r + 1, l + 1), self.corner(c + 1, r + 1, l + 1), self.corner(c + 1, r + 1, l), self.corner(c, r + 1, l)];
                let e = rd8(self.m.img.link(TOP_TURN) + pb(sides[2] + 6) + sides[4]) / 8;
                self.quad((c, r), q, pb(sides[2]), e);
            }
            if near[2] & bit == 0 {
                let q = [self.corner(c, r, l + 1), self.corner(c, r + 1, l + 1), self.corner(c, r + 1, l), self.corner(c, r, l)];
                self.quad((c, r), q, pb(sides[3]), sides[4] / 8);
            }
            if near[3] & bit == 0 {
                let q = [self.corner(c + 1, r + 1, l + 1), self.corner(c + 1, r, l + 1), self.corner(c + 1, r, l), self.corner(c + 1, r + 1, l)];
                self.quad((c, r), q, pb(sides[1]), sides[4] / 8);
            }
            if l == 8 || mask & (bit << 1) == 0 {
                let q = flat(self, l + 1);
                let e = rd8(self.m.img.link(TOP_TURN) + turn * 8 + pb(0x0a)) / 8;
                self.quad((c, r), q, pb(4), e);
            }
            if l > 0 && mask & (bit >> 1) == 0 {
                let q = [self.corner(c, r + 1, l), self.corner(c + 1, r + 1, l), self.corner(c + 1, r, l), self.corner(c, r, l)];
                let e = 8 + rd8(self.m.img.link(UNDER_TURN) + pb(0x0b) + turn * 8) / 8;
                self.quad((c, r), q, pb(5), e);
            }
        }
    }
}

struct Built {
    scene: SceneData,
    sky_texture: Option<u32>,
    models: Option<ModelTex>,
    sprites: Option<SpriteTex>,
    /// Material of each tile.
    mats: Vec<Option<u32>>,
    uv: Vec<[[f32; 2]; 4]>,
    summary: String,
}

fn level_base(m: &Machine) -> Option<u32> {
    let base = rd(m.img.link(LEVEL));
    (base > 0x10000 && mem::readable(base + GRID, 12 * (COLS * ROWS) as u32) && mem::readable(base + SPECIALS, PARTS + 16 * 0x1000 - SPECIALS)).then_some(base)
}

/// The track's identity: the level, its cells' tiles and the tiles' texels (not the heights or shades: some cells
/// move, lights change the shades).
fn track_key(m: &Machine) -> Option<u64> {
    let base = level_base(m)?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ base as u64;
    let mut mix = |v: u32| h = (h ^ v as u64).wrapping_mul(0x0100_0000_01b3);
    for i in (0..(COLS * ROWS) as u32).step_by(5) {
        mix(rd16(base + GRID + 12 * i + 4));
    }
    let tiles = m.img.link(TILES);
    for t in 0..256u32 {
        let p = rd(tiles + 4 * t);
        if mem::readable(p, 256 * 64) {
            mix(rd(p + 256 * 17 + 13) ^ rd(p + 256 * 45 + 41));
        }
    }
    Some(h)
}

/// The track's scene: a texture and a material for each tile, the sky.
fn build(m: &Machine) -> Option<Built> {
    let base = level_base(m)?;
    let started = std::time::Instant::now();
    let pal = palette();
    let mut scene = SceneData::default();
    // the shade table (64 rows x 256 indices) as four 64 x 64 textures, one per 64 indices
    let shades = m.img.link(SHADES);
    let table = scene.textures.len() as u32;
    for k in 0..4u32 {
        let px: Vec<u8> = (0..64u32).flat_map(|row| (0..64u32).map(move |col| rd8(shades + 256 * row + 64 * k + col) as u8)).collect();
        scene.textures.push(TextureData { width: 64, height: 64, format: TexFormat::Indexed8 { palette: pal.clone() }, pixels: px, mipmaps: Mipmaps::None, key: None });
    }
    let tiles = m.img.link(TILES);
    let mut mats = vec![None; 256];
    for (t, slot) in mats.iter_mut().enumerate() {
        let p = rd(tiles + 4 * t as u32);
        if !mem::readable(p, 256 * 63 + 64) {
            continue;
        }
        let mut px = Vec::with_capacity(64 * 64);
        for y in 0..64 {
            px.extend_from_slice(unsafe { mem::slice(p + 256 * y, 64) });
        }
        scene.textures.push(TextureData { width: 64, height: 64, format: TexFormat::Intensity8, pixels: px, mipmaps: Mipmaps::None, key: None });
        *slot = Some(scene.materials.len() as u32);
        scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Lookup { table }, ..Material::opaque(scene.textures.len() as u32 - 1) });
    }
    let sky = rd(m.img.link(SKY_PIC));
    let sky_texture = mem::readable(sky, 65536).then(|| {
        let px = unsafe { mem::slice(sky, 65536) }.to_vec();
        scene.textures.push(TextureData { width: 256, height: 256, format: TexFormat::Indexed8 { palette: pal.clone() }, pixels: px, mipmaps: Mipmaps::None, key: None });
        scene.textures.len() as u32 - 1
    });
    let models = model_texture(m, &mut scene, &pal);
    let sprites = sprite_texture(m, &mut scene, &pal);
    let summary = format!(
        "level {base:#x}: {} tiles, sky {}, models {}, sprites {:?}, {} ms",
        mats.iter().flatten().count(),
        sky_texture.is_some(),
        models.is_some(),
        sprites.as_ref().map(|s| s.ghost),
        started.elapsed().as_millis()
    );
    Some(Built { scene, sky_texture, models, sprites, mats, uv: uv_entries(m), summary })
}

/// The world as the engine has it now: the cells within `radius` of the camera's cell (columns wrap, rows outside
/// the grid are cell 0, as the engine reads them), one range per tile.
fn world_mesh(m: &Machine, b: &Built, fs: &FrameState, radius: i32) -> Option<(FrameMesh, u32)> {
    let base = level_base(m)?;
    let pos = fs.pos;
    let (c0, r0) = ((pos[0] >> 8) as i32, (pos[1] >> 8) as i32);
    let origin = [CELL * c0 as f64, 0.0, -CELL * r0 as f64];
    let view = ShadeView { matrix: fs.matrix, cam: [8.0 * pos[0] as f64, 8.0 * pos[2] as f64, -8.0 * pos[1] as f64], fade: fs.shade_fade };
    let mut w = Builder { m, lv: Level { base }, view, uv: &b.uv, origin, tiles: BTreeMap::new(), faces: 0 };
    for r in r0 - radius..=r0 + radius {
        for c in c0 - radius..=c0 + radius {
            w.cell(c, r);
        }
    }
    let mut mesh = Mesh::default();
    for (t, (vs, is)) in w.tiles {
        let Some(Some(mi)) = b.mats.get(t as usize) else { continue };
        let off = mesh.vertices.len() as u32;
        mesh.vertices.extend_from_slice(&vs);
        let s0 = mesh.indices.len() as u32;
        mesh.indices.extend(is.iter().map(|&i| i + off));
        mesh.ranges.push(MeshRange { material: *mi, indices: s0..mesh.indices.len() as u32 });
    }
    Some((FrameMesh { origin, mesh }, w.faces))
}

// ---------------------------------------------------------------------------------------------------------------
// The models

/// The models' texture (`OBJECTS\DATA\TEX0-0`, the detailed set the game uses at 640 x 480; `TEX0-1` is its
/// quarter-detail one), a row of indices 0..255 added under it for the flat faces, through the shade table.
struct ModelTex {
    opaque: u32,
    keyed: u32,
    /// Per region (`.TAB`: 6 bytes, the offset in the texture and the size): texel x, y.
    regions: Vec<[u32; 2]>,
    /// The texture's rows (the index row is the last).
    rows: u32,
}

/// The models' texture and its two materials (opaque, and index 0 see-through for faces of types 3 and 6) with the
/// shade table (four textures of the same size, the table in their top left 64 x 64).
fn model_texture(m: &Machine, scene: &mut SceneData, pal: &[u32; 256]) -> Option<ModelTex> {
    let px = miles::read_game_file(m, MODEL_TEX)?;
    let tab = miles::read_game_file(m, MODEL_TAB)?;
    if px.len() < 256 || px.len() % 256 != 0 || tab.len() < 6 {
        crate::warn!("hio native: the models' texture ({} bytes) or its table ({} bytes) is not as expected", px.len(), tab.len());
        return None;
    }
    let rows = px.len() as u32 / 256 + 1;
    let mut tex = px;
    tex.extend(0..=255u8);
    let regions = tab.chunks_exact(6).map(|e| {
        let off = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
        [off & 255, off >> 8]
    });
    let shades = m.img.link(SHADES);
    let table = scene.textures.len() as u32;
    for k in 0..4u32 {
        let mut t = vec![0u8; 256 * rows as usize];
        for row in 0..64u32 {
            for col in 0..64u32 {
                t[(256 * row + col) as usize] = rd8(shades + 256 * row + 64 * k + col) as u8;
            }
        }
        scene.textures.push(TextureData { width: 256, height: rows, format: TexFormat::Indexed8 { palette: Box::new(*pal) }, pixels: t, mipmaps: Mipmaps::None, key: None });
    }
    scene.textures.push(TextureData { width: 256, height: rows, format: TexFormat::Intensity8, pixels: tex, mipmaps: Mipmaps::None, key: None });
    let t = scene.textures.len() as u32 - 1;
    let opaque = scene.materials.len() as u32;
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Lookup { table }, ..Material::opaque(t) });
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Lookup { table }, ..Material::chroma_key(t, 0) });
    Some(ModelTex { opaque, keyed: opaque + 1, regions: regions.collect(), rows })
}

/// A frame's models as the game draws them (`31920`), in the scene around the camera.
struct Models {
    origin: [f64; 3],
    /// The camera's matrix (Q14): the view back to the scene is its transpose.
    cam: [f64; 9],
    verts: Vec<Vertex>,
    opaque: Vec<u32>,
    keyed: Vec<u32>,
    mats: (u32, u32),
    faces: u32,
    /// The view's centre and focal length (sprites are placed by their screen corners).
    centre: [f64; 2],
    focal: f64,
    /// Sprites: depth, corners, blended.
    sprites: Vec<(f64, [Vertex; 4], bool)>,
    sprite_mats: (u32, u32),
}

impl Models {
    fn new(fs: &FrameState) -> Models {
        Models {
            origin: [LIFT * fs.pos[0] as f64, LIFT * fs.pos[2] as f64, -LIFT * fs.pos[1] as f64],
            cam: fs.matrix.map(|v| v as f64),
            verts: Vec::new(),
            opaque: Vec::new(),
            keyed: Vec::new(),
            mats: (0, 0),
            faces: 0,
            centre: [fs.centre[0] as f64, fs.centre[1] as f64],
            focal: (fs.focal as f64).max(1.0),
            sprites: Vec::new(),
            sprite_mats: (0, 0),
        }
    }

    /// The scene point of a view point (the engine's view: y up).
    fn scene(&self, e: [f64; 3]) -> [f32; 3] {
        let c = &self.cam;
        std::array::from_fn(|j| ((c[j] * e[0] + c[3 + j] * e[1] + c[6 + j] * e[2]) / 16384.0) as f32)
    }

    /// A sprite about to be blitted (`46220(anchor)`, its parameters in `155c..`) at view depth `z`: its texels into
    /// the atlas, a quad where the game puts it (upright: the rectangle; else turned with the view's roll, as
    /// shadows are), pulled toward the camera. Variants (`461b8`): 0 plain, 1 shaded by the row `[155cb8] >> 8`, 2 / 3 the blend table
    /// (sprite over / under what is there: alpha blending by the table's weight), 6 / 7 the same, shaded, 4 / 5 the
    /// blend table with a fixed colour (worked out here). Index 0 is a hole. False: not taken (the game draws it).
    fn sprite(&mut self, m: &Machine, st: &SpriteTex, atlas: &mut Atlas, anchor: u32, z: f64, shadow: bool) -> bool {
        let l = |a: u32| m.img.link(a);
        let src = rd(l(SPR_SRC));
        let pitch = rd(l(SPR_PITCH)) as i32;
        let (sw, sh) = (rd(l(SPR_SRC_W)) as i32, rd(l(SPR_SRC_H)) as i32);
        let (x, y) = (rd(l(SPR_X)) as i32, rd(l(SPR_Y)) as i32);
        let (w, h) = (rd(l(SPR_W)) as i32, rd(l(SPR_H)) as i32);
        let upright = rd8(l(SPR_UPRIGHT)) != 0;
        let variant = rd(l(SPR_VARIANT));
        let row = ((rd(l(SPR_SHADE)) as i32) >> 8).clamp(0, 63) as u32;
        let (sn, cs) = (rd(l(SPR_SIN)) as i32, rd(l(SPR_COS)) as i32);
        let aw = sw.unsigned_abs();
        if variant > 7 || aw == 0 || aw > 512 || sh <= 0 || sh > 512 || pitch <= 0 || w <= 0 || h <= 0 || z < 16.0 {
            return false;
        }
        let start = if sw < 0 { src.wrapping_sub(aw - 1) } else { src };
        if !mem::readable(start, pitch as u32 * (sh as u32 - 1) + aw) {
            return false;
        }
        let ghost = l(GHOST);
        let mut px = Vec::with_capacity((aw * sh as u32) as usize);
        for j in 0..sh as u32 {
            px.extend_from_slice(unsafe { mem::slice(start + pitch as u32 * j, aw) });
        }
        if variant == 4 || variant == 5 {
            for v in px.iter_mut().filter(|v| **v != 0) {
                *v = rd8(ghost + if variant == 4 { 0x400 | *v as u32 } else { (*v as u32) << 8 | 5 }) as u8;
            }
        }
        let mut key: u64 = 0xcbf2_9ce4_8422_2325 ^ ((aw as u64) << 32 | sh as u64);
        for c in px.chunks(8) {
            let mut b = [0u8; 8];
            b[..c.len()].copy_from_slice(c);
            key = (key ^ u64::from_le_bytes(b)).wrapping_mul(0x0100_0000_01b3);
        }
        let Some([ax, ay, _, _]) = atlas.place(key, aw, sh as u32, &px) else { return false };
        // the screen corners (top left, top right, bottom right, bottom left)
        let (xf, yf, wf, hf) = (x as f64, y as f64, w as f64, h as f64);
        let corners: [[f64; 2]; 4] = if upright {
            let a = (w + h) >> 2;
            let (c, s) = (((cs as i64 * a as i64) >> 16) as i32, ((sn as i64 * a as i64) >> 16) as i32);
            let (x0, y0) = match anchor {
                1 => (x - s - a, y - c - a),
                2 => (x + s - a, y + c - a),
                _ => (x, y),
            };
            let (x0, y0) = (x0 as f64, y0 as f64);
            [[x0, y0], [x0 + wf, y0], [x0 + wf, y0 + hf], [x0, y0 + hf]]
        } else {
            let (s, c) = (sn as f64 / 65536.0, cs as f64 / 65536.0);
            let (u, v) = ([c, -s], [s, c]);
            let p0 = match anchor {
                0 | 2 => [xf - wf / 2.0 * u[0], yf - wf / 2.0 * u[1]],
                1 => [xf - wf / 2.0 * u[0] - hf * v[0], yf - wf / 2.0 * u[1] - hf * v[1]],
                _ => [xf, yf],
            };
            [p0, [p0[0] + wf * u[0], p0[1] + wf * u[1]], [p0[0] + wf * u[0] + hf * v[0], p0[1] + wf * u[1] + hf * v[1]], [p0[0] + hf * v[0], p0[1] + hf * v[1]]]
        };
        // pulled toward the camera, as the game sorts them over the world (painter's order by depth: the cells a
        // sprite stands on are drawn before it): sprites by a cell (800h) and half their size, shadows (the game
        // sorts them a cell nearer, `479c5`) by two cells and their size
        let size = wf.max(hf) * z / self.focal;
        let zp = (z - if shadow { 4096.0 + size } else { 2048.0 + size / 2.0 }).max(70.0);
        let (u0, u1) = (ax as f32 / ATLAS_W as f32, (ax + aw) as f32 / ATLAS_W as f32);
        let (u0, u1) = if sw < 0 { (u1, u0) } else { (u0, u1) };
        let (v0, v1) = (ay as f32 / ATLAS_H as f32, (ay + sh as u32) as f32 / ATLAS_H as f32);
        let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        let r = if matches!(variant, 1 | 6 | 7) { (row * 4).min(255) as u8 } else { 128 };
        let blend = matches!(variant, 2 | 3 | 6 | 7);
        let alpha = match variant {
            2 | 6 => st.ghost,
            3 | 7 => 1.0 - st.ghost,
            _ => 1.0,
        };
        let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        let vs: [Vertex; 4] = std::array::from_fn(|k| {
            let [sx, sy] = corners[k];
            let e = [(sx - self.centre[0]) * zp / self.focal, (self.centre[1] - sy) * zp / self.focal, zp];
            Vertex { pos: self.scene(e), normal: [0.0; 3], uv: uvs[k], color: [r, r, r, a] }
        });
        self.sprite_mats = (st.plain, st.blend);
        self.sprites.push((zp, vs, blend));
        true
    }

    /// A mesh about to be drawn (`MESH_FACES`): its faces the game would draw (facing the camera; types 0 and 4
    /// flat, 2, 3, 5, 6 textured, 3 and 6 with index 0 see-through, 1 none) with the game's colours: textured at
    /// shade 32 (the texel as it is), type 0 its index, type 4 its index at shade 64 - the mean of its corners'
    /// (the mesh's byte per vertex, plus the light when lit, / 4), as `22d9f`.
    fn add(&mut self, m: &Machine, tex: &ModelTex, f: &HookFrame) {
        let l = |a: u32| m.img.link(a);
        let (mesh, light, draw) = (f.stack(0), f.stack(4), f.stack(11));
        if !mem::readable(mesh, 0x16) || !mem::readable(draw, 0x10) {
            return;
        }
        let (nf, nv, faces, bytes) = (rd16(mesh + 2), rd16(mesh + 4), rd(mesh + 6), rd(mesh + 0x12));
        let matp = rd(draw + 0xa);
        let lit = rd8(draw + 0xe) & 1 != 0;
        if nv == 0 || nv > 256 || !mem::readable(faces, 12 * nf) || !mem::readable(matp, 36) || !mem::readable(bytes, nv) || (lit && !mem::readable(light, 8 * nv)) {
            return;
        }
        let mx: [f64; 9] = std::array::from_fn(|k| rd(matp + 4 * k as u32) as i32 as f64);
        let pos: [f64; 3] = std::array::from_fn(|k| rd(l(MODEL_POS) + 4 * k as u32) as i32 as f64);
        let view: Vec<[f64; 3]> = (0..nv)
            .map(|i| {
                let b = l(MODEL_VERTS) + 0x1c * i;
                let o = [rd(b + 0x10) as i32 as f64, rd(b + 0x14) as i32 as f64, rd(b + 0x18) as i32 as f64];
                std::array::from_fn(|k| (mx[3 * k] * o[0] + mx[3 * k + 1] * o[1] + mx[3 * k + 2] * o[2]) / 16384.0 + pos[k])
            })
            .collect();
        let shade = |v: u32| -> u32 {
            let s = rd8(bytes + v) as i32 + if lit { rd16s(light + 8 * v + 6) } else { 0 };
            (s >> 2) as u8 as u32
        };
        self.mats = (tex.opaque, tex.keyed);
        let (h, ramp) = (tex.rows as f32, (tex.rows - 1) as f32 + 0.5);
        let mut p = faces;
        for _ in 0..nf {
            let (ty, face) = (rd8(p), p);
            p += if matches!(ty, 2 | 3 | 5 | 6) { 12 } else { 6 };
            let v = [rd8(face + 2), rd8(face + 3), rd8(face + 4)];
            if ty == 1 || ty > 6 || v.iter().any(|&i| i >= nv) {
                continue;
            }
            let q = v.map(|i| view[i as usize]);
            // facing the camera as `20f00` has it on the screen (y up in the view): det(q0, q1, q2) < 0
            let det = q[0][0] * (q[1][1] * q[2][2] - q[1][2] * q[2][1]) - q[0][1] * (q[1][0] * q[2][2] - q[1][2] * q[2][0]) + q[0][2] * (q[1][0] * q[2][1] - q[1][1] * q[2][0]);
            if det >= 0.0 || q.iter().all(|e| e[2] < 1.0) {
                continue;
            }
            let k = rd8(face + 5);
            let (uv, row): ([[f32; 2]; 3], u32) = match ty {
                0 | 4 => {
                    let row = if ty == 0 { 32 } else { 64u32.saturating_sub((shade(v[0]) + shade(v[1]) + shade(v[2])) / 3) };
                    ([[(k as f32 + 0.5) / 256.0, ramp / h]; 3], row)
                }
                _ => {
                    let Some(&[x, y]) = tex.regions.get(k as usize) else { continue };
                    (std::array::from_fn(|j| [(x + rd8(face + 6 + 2 * j as u32)) as f32 / 256.0, (y + rd8(face + 7 + 2 * j as u32)) as f32 / h]), 32)
                }
            };
            let r = (row * 4).min(255) as u8;
            let base = self.verts.len() as u32;
            for j in 0..3 {
                self.verts.push(Vertex { pos: self.scene(q[j]), normal: [0.0; 3], uv: uv[j], color: [r, r, r, 255] });
            }
            let list = if matches!(ty, 3 | 6) { &mut self.keyed } else { &mut self.opaque };
            list.extend([base, base + 1, base + 2]);
            self.faces += 1;
        }
    }

    fn mesh(mut self) -> FrameMesh {
        // sprites: plain ones, then the blended far to near (as the game draws them)
        self.sprites.sort_by(|a, b| a.2.cmp(&b.2).then(b.0.total_cmp(&a.0)));
        let (mut plain, mut blended) = (Vec::new(), Vec::new());
        for (_, q, blend) in &self.sprites {
            let base = self.verts.len() as u32;
            self.verts.extend_from_slice(q);
            let list = if *blend { &mut blended } else { &mut plain };
            list.extend([base, base + 1, base + 2, base + 2, base + 3, base]);
        }
        let mut mesh = Mesh { vertices: self.verts, ..Default::default() };
        for (list, mat) in [(self.opaque, self.mats.0), (self.keyed, self.mats.1), (plain, self.sprite_mats.0), (blended, self.sprite_mats.1)] {
            if !list.is_empty() {
                let s0 = mesh.indices.len() as u32;
                mesh.indices.extend(list);
                mesh.ranges.push(MeshRange { material: mat, indices: s0..mesh.indices.len() as u32 });
            }
        }
        FrameMesh { origin: self.origin, mesh }
    }
}

/// The sprites' atlas (`ATLAS_W` x `ATLAS_H` index and alpha texels) and its materials (plain: index 0 a hole;
/// blended) with the shade table (as the models'); `ghost`: the blend table's weight of its first colour.
struct SpriteTex {
    tex: u32,
    plain: u32,
    blend: u32,
    ghost: f32,
}

fn sprite_texture(m: &Machine, scene: &mut SceneData, pal: &[u32; 256]) -> Option<SpriteTex> {
    let g = m.img.link(GHOST);
    if !mem::readable(g, 65536) {
        return None;
    }
    // the blend table's colour of a over b, as w a + (1 - w) b (least squares)
    let rgb = |i: u32| [(pal[i as usize] >> 16) & 255, (pal[i as usize] >> 8) & 255, pal[i as usize] & 255].map(|v| v as f64);
    let (mut num, mut den) = (0.0, 0.0);
    for a in (1..256u32).step_by(3) {
        for b in (1..256u32).step_by(5) {
            let (ca, cb, ct) = (rgb(a), rgb(b), rgb(rd8(g + (a << 8 | b))));
            for k in 0..3 {
                num += (ct[k] - cb[k]) * (ca[k] - cb[k]);
                den += (ca[k] - cb[k]) * (ca[k] - cb[k]);
            }
        }
    }
    let ghost = if den > 0.0 { (num / den).clamp(0.0, 1.0) as f32 } else { 0.5 };
    let shades = m.img.link(SHADES);
    let table = scene.textures.len() as u32;
    for k in 0..4u32 {
        let mut t = vec![0u8; (ATLAS_W * ATLAS_H) as usize];
        for row in 0..64u32 {
            for col in 0..64u32 {
                t[(ATLAS_W * row + col) as usize] = rd8(shades + 256 * row + 64 * k + col) as u8;
            }
        }
        scene.textures.push(TextureData { width: ATLAS_W, height: ATLAS_H, format: TexFormat::Indexed8 { palette: Box::new(*pal) }, pixels: t, mipmaps: Mipmaps::None, key: None });
    }
    scene.textures.push(TextureData { width: ATLAS_W, height: ATLAS_H, format: TexFormat::AlphaIntensity88, pixels: vec![0; (2 * ATLAS_W * ATLAS_H) as usize], mipmaps: Mipmaps::None, key: None });
    let tex = scene.textures.len() as u32 - 1;
    let plain = scene.materials.len() as u32;
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Lookup { table }, ..Material::chroma_key(tex, 0) });
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Lookup { table }, transparency: Transparency::Blended(Blend::ALPHA), ..Material::opaque(tex) });
    Some(SpriteTex { tex, plain, blend: plain + 1, ghost })
}

/// The sprites' texels, packed in rows (a texel apart); started over when full.
#[derive(Default)]
struct Atlas {
    map: HashMap<u64, [u32; 4]>,
    x: u32,
    y: u32,
    row_h: u32,
    /// Index, alpha.
    pixels: Vec<u8>,
    dirty: bool,
    resets: u32,
}

impl Atlas {
    fn place(&mut self, key: u64, w: u32, h: u32, px: &[u8]) -> Option<[u32; 4]> {
        if let Some(r) = self.map.get(&key) {
            return Some(*r);
        }
        if w + 1 > ATLAS_W || h + 1 > ATLAS_H || px.len() < (w * h) as usize {
            return None;
        }
        if self.pixels.is_empty() {
            self.pixels = vec![0; (2 * ATLAS_W * ATLAS_H) as usize];
        }
        if self.x + w + 1 > ATLAS_W {
            (self.x, self.y, self.row_h) = (0, self.y + self.row_h, 0);
        }
        if self.y + h + 1 > ATLAS_H {
            self.map.clear();
            self.pixels.fill(0);
            (self.x, self.y, self.row_h) = (0, 0, 0);
            self.resets += 1;
        }
        let (x, y) = (self.x, self.y);
        for j in 0..h {
            for i in 0..w {
                let v = px[(j * w + i) as usize];
                let o = (2 * ((y + j) * ATLAS_W + x + i)) as usize;
                self.pixels[o] = v;
                self.pixels[o + 1] = if v == 0 { 0 } else { 255 };
            }
        }
        self.x += w + 1;
        self.row_h = self.row_h.max(h + 1);
        self.dirty = true;
        let r = [x, y, w, h];
        self.map.insert(key, r);
        Some(r)
    }
}

/// A sprite record (`47ad0`) or a shadow's (`484c0`): the depth of the sprite `46220` draws for it.
fn sprite_rec(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    with_native(|n| n.sprite_rec = Some((BLIT_FROM_SPRITE, f.stack(1))));
    HookResult::Resume(tramp)
}

fn shadow_rec(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    with_native(|n| n.sprite_rec = Some((BLIT_FROM_SHADOW, f.stack(1))));
    HookResult::Resume(tramp)
}

/// A sprite of a sprite or shadow record: kept for the native view (and not drawn by the game under it).
fn blit(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let (ret, anchor) = (f.stack(0), f.stack(1));
    let mm: &Machine = m;
    let taken = with_native(|n| {
        let Native { models, built, atlas, drawing, sprite_rec, .. } = n;
        let Some((from, rec)) = *sprite_rec else { return false };
        let (Some(md), Some((_, b))) = (models.as_mut(), built.as_ref()) else { return false };
        let Some(st) = b.sprites.as_ref() else { return false };
        if ret != mm.img.link(from) || !mem::readable(rec, 0x18) {
            return false;
        }
        // the record (`47820`): its point on the screen and its distance d = z + (|x| + |y|) / 4 (`20ad0`)
        let at = if from == BLIT_FROM_SPRITE { 0xc } else { 8 };
        let (sx, sy, d) = (rd(rec + at) as i32 as f64, rd(rec + at + 4) as i32 as f64, rd(rec + at + 8) as i32 as f64);
        let z = d / (1.0 + ((sx - md.centre[0]).abs() + (sy - md.centre[1]).abs()) / (4.0 * md.focal));
        md.sprite(mm, st, atlas, anchor, z, from == BLIT_FROM_SHADOW) && *drawing
    });
    if taken { HookResult::Return(0) } else { HookResult::Resume(tramp) }
}

/// A model's faces: kept for the native view (and not drawn by the game under it).
fn model(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let mm: &Machine = m;
    let skip = with_native(|n| {
        let (Some(md), Some((_, b))) = (n.models.as_mut(), n.built.as_ref()) else { return false };
        let Some(tex) = b.models.as_ref() else { return false };
        md.add(mm, tex, f);
        n.drawing
    });
    if skip { HookResult::Resume(m.img.link(MESH_DONE)) } else { HookResult::Resume(tramp) }
}

// ---------------------------------------------------------------------------------------------------------------
// The frames

/// A drawn frame's view, kept at its sky.
#[derive(Clone, Copy, Debug)]
struct FrameState {
    matrix: [i32; 9],
    pos: [u32; 3],
    focal: f32,
    size: (u32, u32),
    centre: [f32; 2],
    far: f32,
    fade: f32,
    /// The shade's fade (`ShadeView::fade`).
    shade_fade: [i64; 4],
    /// The sky: texel at the view's top left, its change per pixel along x, along y; None: no sky (fog colour).
    sky: Option<[f32; 6]>,
}

#[derive(Default)]
struct Native {
    built: Option<(u64, Built)>,
    uploaded: Option<u64>,
    failed: bool,
    pal_hash: u64,
    pal_same: u32,
    /// The frame drawn since the last shown picture (its world, then its models), and the last one.
    pending: Option<(FrameState, Vec<FrameMesh>)>,
    last: Option<(FrameState, Vec<FrameMesh>)>,
    /// The models of the frame being drawn.
    models: Option<Models>,
    /// The sprite record whose sprite is drawn next: (`46220`'s return address, the record).
    sprite_rec: Option<(u32, u32)>,
    atlas: Atlas,
    /// Sprites (plain, blended) of the last frame taken; pictures written (`SR_HIO_CPU` with frame 0).
    frame_sprites: (usize, usize),
    written: u32,
    /// The palette of the last frame with a world (the last frame is shown again only under it: menus have their
    /// own palette and may use the key index); the native view was drawn at the last picture; pictures still to clear
    /// (the view beyond the picture, widescreen, keeps the last frame otherwise).
    last_pal: u64,
    native_on: bool,
    clears_due: u32,
    drawing: bool,
    /// Uses of each index in the race's pictures before the native view starts; the key chosen.
    seen: Vec<u64>,
    key: Option<u8>,
    frames: u64,
    shown: u64,
}

static NATIVE: Mutex<Option<Native>> = Mutex::new(None);

impl Native {
    /// The frame drawn since the last shown picture, its models added.
    fn take_pending(&mut self) -> Option<(FrameState, Vec<FrameMesh>)> {
        let mut p = self.pending.take()?;
        if let Some(md) = self.models.take() {
            self.frame_sprites = (md.sprites.iter().filter(|s| !s.2).count(), md.sprites.iter().filter(|s| s.2).count());
            let mesh = md.mesh();
            if !mesh.mesh.vertices.is_empty() {
                p.1.push(mesh);
            }
        }
        Some(p)
    }
}

fn with_native<R>(f: impl FnOnce(&mut Native) -> R) -> R {
    let mut g = NATIVE.lock().unwrap();
    f(g.get_or_insert_with(Native::default))
}

fn palette_hash() -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in crate::vga::palette().iter().flatten() {
        h = (h ^ *c as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The frame's view as the engine has it at its sky (`26c6b`; `pitch`: the pitch angle, in eax there).
fn frame_state(m: &Machine, pitch: u32) -> FrameState {
    let l = |a: u32| m.img.link(a);
    let (w, h) = (rd(l(WIDTH)), rd(l(HEIGHT)));
    let matrix: [i32; 9] = std::array::from_fn(|k| rd(l(MATRIX) + 4 * k as u32) as i32);
    let pos = [rd16(l(CAM)), rd16(l(CAM) + 2), rd16(l(CAM) + 4)];
    let (cx, cy) = match (rd(l(CENTRE)) as i32, rd(l(CENTRE) + 4) as i32) {
        (x, y) if x > 0 && y > 0 => (x, y),
        _ => (w as i32 / 2, h as i32 / 2),
    };
    let far = match rd(l(FAR)) as i32 {
        f if f > 0 => f,
        _ => (rd(l(VIEW_CELLS)) as i32).max(1) << 11,
    };
    let fade = match rd(l(FADE)) as i32 {
        f if f > 0 && f < far => f,
        _ => far * 3 / 4,
    };
    // 224c0: the sky picture through an affine map (16.16 texels), rolled with the view
    let sky = (rd(l(SKY_ON)) != 0 && w > 0).then(|| {
        let wi = w as i32;
        let roll = rd(l(ROLL)) & 0x7ff;
        let a = rd(l(SIN) + 4 * roll) as i32;
        let b = rd(l(COS) + 4 * roll) as i32;
        let s508 = b.wrapping_shl(8) / wi;
        let s50c = a.wrapping_shl(8) / wi;
        let p = (rd(l(SIN) + 4 * (pitch & 0x7ff)) as i32) >> 10;
        let x0 = (a.wrapping_mul(p).wrapping_neg() >> 16) + cx;
        let y0 = cy - (b.wrapping_mul(p) >> 16);
        let yaw = rd(l(YAW)) as i32;
        let u0 = yaw.wrapping_shl(14).wrapping_sub(s508.wrapping_mul(x0).wrapping_sub(s50c.wrapping_mul(y0)));
        let v0 = x0.wrapping_mul(s50c).wrapping_add(y0.wrapping_mul(s508)).wrapping_neg();
        let k = 1.0 / 65536.0;
        [u0 as f32 * k, v0 as f32 * k, s508 as f32 * k, s50c as f32 * k, -s50c as f32 * k, s508 as f32 * k]
    });
    FrameState {
        matrix,
        pos,
        focal: rd(l(FOCAL)) as i32 as f32,
        size: (w, h),
        centre: [cx as f32, cy as f32],
        far: far as f32,
        fade: fade as f32,
        shade_fade: [fade as i64, far as i64, rd(l(FADE_TO)) as i32 as i64, rd(l(FADE_DIV)) as i32 as i64],
        sky,
    }
}

/// The sky's test in `26b40`: decide whether this frame's world is native, keep its view; under the native view
/// the view is filled with the key instead of the sky (only what the game draws over it then covers the native
/// picture). The scene of a new track is built once its palette has settled (races start with a fade).
fn sky(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let key = track_key(m);
    let ph = palette_hash();
    let need = with_native(|n| {
        n.frames += 1;
        if ph == n.pal_hash {
            n.pal_same += 1;
        } else {
            (n.pal_hash, n.pal_same) = (ph, 0);
        }
        key.is_some() && !n.failed && n.built.as_ref().map(|b| b.0) != key && n.pal_same >= 15
    });
    if need {
        if let Some(b) = build(m) {
            crate::info!("hio native: scene: {}", b.summary);
            with_native(|n| {
                n.built = key.map(|k| (k, b));
                n.atlas = Atlas::default();
            });
        }
    }
    let st = frame_state(m, f.eax);
    let radius = (rd(m.img.link(VIEW_CELLS)) as i32).clamp(1, 96) + MARGIN;
    let mm: &Machine = m;
    let native = with_native(|n| {
        let built = key.is_some() && n.built.as_ref().map(|b| b.0) == key;
        let ready = built && if fake() || skip() { true } else { n.uploaded == key && n.key.is_some() };
        if ready && skip() {
            n.key = Some(SKIP_KEY);
        }
        n.drawing = ready && !fake();
        if ready {
            let world = n.built.as_ref().and_then(|b| world_mesh(mm, &b.1, &st, radius));
            if let Some((mesh, faces)) = world {
                if n.frames % 300 == 0 {
                    crate::debug!("hio native: frame {}: {faces} faces, {} vertices around {:?}", n.frames, mesh.mesh.vertices.len(), st.pos);
                }
                n.pending = Some((st, vec![mesh]));
            }
            n.models = Some(Models::new(&st));
        }
        n.drawing.then(|| n.key.unwrap())
    });
    let Some(k) = native else { return HookResult::Resume(tramp) };
    let l = |a: u32| m.img.link(a);
    let (buf, pitch, w, h) = (rd(l(BUF)), rd(l(PITCH)), rd(l(WIDTH)), rd(l(HEIGHT)));
    if w > 0 && h > 0 && pitch >= w && mem::readable(buf, pitch * (h - 1) + w) {
        for y in 0..h {
            unsafe { mem::slice_mut(buf + pitch * y, w) }.fill(k);
        }
    }
    HookResult::Resume(m.img.link(SKY_DONE))
}

/// A cell's ground and blocks: none under the native view (its objects were collected just before).
fn cell(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if with_native(|n| n.drawing) { HookResult::Resume(m.img.link(CELL_NEXT)) } else { HookResult::Resume(tramp) }
}

fn rgb(pal: &[[u8; 3]; 256], i: u8) -> u32 {
    let e = |v: u8| ((v as u32 & 63) << 2) | ((v as u32 & 63) >> 4);
    let d = pal[i as usize];
    (e(d[0]) << 16) | (e(d[1]) << 8) | e(d[2])
}

/// The native view of a frame: the engine's camera, projection, fog and sky, the world around it.
fn frame_data(fs: &FrameState, meshes: Vec<FrameMesh>, sky_tex: Option<u32>, dac: &[[u8; 3]; 256]) -> FrameData {
    let q = 1.0 / 16384.0;
    let mm = fs.matrix.map(|v| v as f32 * q);
    let rot = [mm[0], mm[1], mm[2], -mm[3], -mm[4], -mm[5], mm[6], mm[7], mm[8]];
    let pos = [LIFT * fs.pos[0] as f64, LIFT * fs.pos[2] as f64, -LIFT * fs.pos[1] as f64];
    let fog_rgb = rgb(dac, 255);
    let proj = Projection { center: fs.centre, scale: [fs.focal, fs.focal], near: 64.0, far: fs.far + 1024.0 };
    let (w, h) = (fs.size.0 as f32, fs.size.1 as f32);
    let sky = match (fs.sky, sky_tex) {
        (Some(s), Some(t)) => Some(Sky { texture: t, s: [s[0], 0.0], t: [s[1], 0.0], horizon: h, ground: None, axes: Some([[s[2], s[3]], [s[4], s[5]]]) }),
        _ => None,
    };
    let c = [(fog_rgb >> 16) as u8, (fog_rgb >> 8) as u8, fog_rgb as u8, 255];
    let view = View {
        camera: Camera { pos, rot, proj },
        viewport: [0.0, 0.0, w, h],
        mirror: false,
        clear: Some(c),
        fog: Some(Fog::linear(fog_rgb, fs.fade, fs.far)),
        sky,
    };
    FrameData { views: vec![view], meshes, ..Default::default() }
}

/// At every shown picture (`vga::frame`): upload a new scene, choose the key, draw the native view of the frame
/// the picture shows (or the last, when a picture without a new world still shows the key).
fn underlay(b: &mut dyn crate::glide::Backend, size: (u32, u32), pixels: &mut [u8]) -> Option<u8> {
    let mut g = NATIVE.lock().unwrap();
    let n = g.get_or_insert_with(Native::default);
    n.shown += 1;
    let pending = n.take_pending();
    let pal = palette_hash();
    if pending.is_some() {
        n.last = pending.clone();
        n.last_pal = pal;
    }
    if n.key.is_none() {
        // the race's own pictures (a world was drawn for them) before the native view
        if pending.is_some() {
            n.seen.resize(256, 0);
            for &i in pixels.iter() {
                n.seen[i as usize] += 1;
            }
        }
    }
    if let Some((key, built)) = &n.built {
        if n.uploaded != Some(*key) && !n.failed {
            match b.native_scene(&built.scene) {
                Ok(()) => {
                    n.uploaded = Some(*key);
                    if n.key.is_none() {
                        n.seen.resize(256, 0);
                        let k = (1..255usize).min_by_key(|&i| n.seen[i]).unwrap();
                        n.key = Some(k as u8);
                        crate::info!("hio native: key index {k} (seen {} times before)", n.seen[k]);
                    }
                }
                Err(e) => {
                    crate::warn!("hio native: the renderer refused the scene: {e}");
                    n.failed = true;
                }
            }
        }
    }
    let k = n.key?;
    let shown = match pending.filter(|_| n.uploaded.is_some()) {
        Some(p) => Some(p),
        None if n.uploaded.is_some() && pal == n.last_pal && pixels.iter().any(|&i| i == k) => n.last.clone(),
        None => None,
    };
    let Some((fs, world)) = shown.filter(|p| p.0.size == size) else {
        // not native (a menu): clear what the native view left (both buffers and one more)
        if std::mem::take(&mut n.native_on) {
            n.clears_due = 3;
        }
        if n.clears_due > 0 {
            n.clears_due -= 1;
            if let Some((fs, _)) = &n.last {
                let mut fd = frame_data(fs, Vec::new(), None, &crate::vga::palette());
                fd.views[0].clear = Some([0, 0, 0, 255]);
                fd.views[0].fog = None;
                fd.views[0].sky = None;
                if let Err(e) = b.native_frame(&fd).and_then(|_| b.native_view(&fd, 0).map(|_| ())) {
                    crate::warn!("hio native: clearing: {e}");
                }
            }
        }
        return None;
    };
    n.native_on = true;
    let sky_tex = n.built.as_ref().and_then(|b| b.1.sky_texture);
    let mut fd = frame_data(&fs, world, sky_tex, &crate::vga::palette());
    if n.atlas.dirty {
        if let Some(st) = n.built.as_ref().and_then(|b| b.1.sprites.as_ref()) {
            fd.texture_updates.push((st.tex, n.atlas.pixels.clone()));
        }
        n.atlas.dirty = false;
    }
    if let Err(e) = b.native_frame(&fd).and_then(|_| b.native_view(&fd, 0).map(|_| ())) {
        crate::warn!("hio native: {e}");
        return None;
    }
    if n.shown % 600 == 1 {
        crate::debug!("hio native: picture {}: camera {:?}, focal {}, fog {}..{}", n.shown, fs.pos, fs.focal, fs.fade, fs.far);
    }
    Some(k)
}

// ---------------------------------------------------------------------------------------------------------------
// Diagnostics: CPU pictures beside the game's

/// At every shown picture (from the profile's present): `SR_HIO_CPU=DIR,FRAME,...` writes the game's picture and
/// the scene drawn on the CPU with the frame's view (`fake` mode: the game draws its own world).
pub fn present(_m: &Machine) {
    static SPEC: std::sync::OnceLock<Option<(std::path::PathBuf, Vec<u64>)>> = std::sync::OnceLock::new();
    let Some((dir, frames)) = SPEC.get_or_init(|| {
        let v = std::env::var("SR_HIO_CPU").ok()?;
        let mut it = v.split(',');
        let dir = std::path::PathBuf::from(it.next()?);
        Some((dir, it.filter_map(|f| f.trim().parse().ok()).collect()))
    }) else {
        return;
    };
    if mode().is_none() || !fake() {
        return;
    }
    let mut g = NATIVE.lock().unwrap();
    let n = g.get_or_insert_with(Native::default);
    n.shown += 1;
    let Some((fs, world)) = n.take_pending() else { return };
    let atlas = n.atlas.pixels.clone();
    let Some((_, built)) = &mut n.built else { return };
    if let Some(t) = built.sprites.as_ref().map(|s| s.tex as usize) {
        if !atlas.is_empty() {
            built.scene.textures[t].pixels = atlas;
        }
    }
    // frame 0 in the list: every 25th frame with blended sprites, 12 at most
    let auto = frames.contains(&0) && n.frame_sprites.1 > 0 && n.written < 12 && n.shown % 25 == 0;
    if !frames.contains(&n.shown) && !auto {
        return;
    }
    n.written += 1;
    let Some((w, h, px)) = crate::vga::picture() else { return };
    let dac = crate::vga::palette();
    let e = |v: u8| ((v as u32 & 63) << 2 | (v as u32 & 63) >> 4) as u8;
    let mut game = format!("P6\n{w} {h}\n255\n").into_bytes();
    for &i in &px {
        game.extend(dac[i as usize].map(e));
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(format!("game{}.ppm", n.shown)), &game);
    let fd = frame_data(&fs, world, built.sky_texture, &dac);
    let rgbs = cpu_render(&built.scene, &fd.meshes, &fd.views[0], w as usize, h as usize);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for c in rgbs {
        out.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    let _ = std::fs::write(dir.join(format!("cpu{}.ppm", n.shown)), &out);
    crate::info!("hio native: pictures of frame {} written (camera {:?}, matrix {:?}, focal {}, sprites {:?})", n.shown, fs.pos, fs.matrix, fs.focal, n.frame_sprites);
}

fn texel(t: &TextureData, s: f32, u: f32) -> u32 {
    let (w, h) = (t.width as i64, t.height as i64);
    let x = ((s * w as f32).floor() as i64).rem_euclid(w) as usize;
    let y = ((u * h as f32).floor() as i64).rem_euclid(h) as usize;
    let i = t.pixels[y * w as usize + x];
    match &t.format {
        TexFormat::Indexed8 { palette } => palette[i as usize],
        _ => 0xff00ff,
    }
}

type CpuVertex = ([f64; 3], [f32; 2], [f64; 4]);

/// A triangle (view space) cut at depth `near`: none, one or two triangles.
fn clip_near(t: &[CpuVertex; 3], near: f64) -> Vec<[CpuVertex; 3]> {
    let mut poly: Vec<CpuVertex> = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        let (ina, inb) = (a.0[2] >= near, b.0[2] >= near);
        if ina {
            poly.push(a);
        }
        if ina != inb {
            let f = (near - a.0[2]) / (b.0[2] - a.0[2]);
            let l = |x: f64, y: f64| x + (y - x) * f;
            poly.push((
                std::array::from_fn(|k| l(a.0[k], b.0[k])),
                [l(a.1[0] as f64, b.1[0] as f64) as f32, l(a.1[1] as f64, b.1[1] as f64) as f32],
                std::array::from_fn(|k| l(a.2[k], b.2[k])),
            ));
        }
    }
    (1..poly.len().saturating_sub(1)).map(|i| [poly[0], poly[i], poly[i + 1]]).collect()
}

/// The view drawn on the CPU (sky, depth-tested textured triangles with their vertex colours, fog), 0xRRGGBB.
fn cpu_render(sc: &SceneData, meshes: &[FrameMesh], v: &View, w: usize, h: usize) -> Vec<u32> {
    let cam = &v.camera;
    let mut out = vec![v.clear.map_or(0, |c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32); w * h];
    if let Some(sky) = v.sky {
        if let (Some([ax, ay]), Some(t)) = (sky.axes, sc.textures.get(sky.texture as usize)) {
            for y in 0..h {
                for x in 0..w {
                    let s = sky.s[0] + ax[0] * x as f32 + ay[0] * y as f32;
                    let u = sky.t[0] + ax[1] * x as f32 + ay[1] * y as f32;
                    out[y * w + x] = texel(t, s / 256.0, u / 256.0);
                }
            }
        }
    }
    let fog = v.fog;
    let mut zb = vec![f32::INFINITY; w * h];
    let r = &cam.rot;
    let to_view = |p: [f64; 3]| {
        let d = [p[0] - cam.pos[0], p[1] - cam.pos[1], p[2] - cam.pos[2]];
        [0, 1, 2].map(|k| r[k * 3] as f64 * d[0] + r[k * 3 + 1] as f64 * d[1] + r[k * 3 + 2] as f64 * d[2])
    };
    for fm in meshes {
        let mesh = &fm.mesh;
        for range in &mesh.ranges {
            let Some(mat) = sc.materials.get(range.material as usize) else { continue };
            let Some(tex) = mat.texture.and_then(|t| sc.textures.get(t as usize)) else { continue };
            let lookup = match mat.combine {
                Combine::Lookup { table } => Some(table as usize),
                _ => None,
            };
            let keyed = matches!(mat.transparency, Transparency::ChromaKey { .. });
            let blended = matches!(mat.transparency, Transparency::Blended(_));
            let idx = &mesh.indices[range.indices.start as usize..range.indices.end as usize];
            for t in idx.chunks_exact(3) {
                let vs = [t[0], t[1], t[2]].map(|i| {
                    let vx = &mesh.vertices[i as usize];
                    let p = [fm.origin[0] + vx.pos[0] as f64, fm.origin[1] + vx.pos[1] as f64, fm.origin[2] + vx.pos[2] as f64];
                    (to_view(p), vx.uv, [0, 1, 2, 3].map(|k| vx.color[k] as f64 / 255.0))
                });
                let near = cam.proj.near as f64;
                if vs.iter().all(|(e, _, _)| e[2] < near || e[2] > cam.proj.far as f64) {
                    continue;
                }
                for vs in clip_near(&vs, near) {
                let sp = vs.map(|(e, uv, c)| {
                    let iz = 1.0 / e[2];
                    (cam.proj.center[0] as f64 + cam.proj.scale[0] as f64 * e[0] * iz, cam.proj.center[1] as f64 + cam.proj.scale[1] as f64 * e[1] * iz, iz, uv[0] as f64 * iz, uv[1] as f64 * iz, c.map(|v| v * iz))
                });
                let area = (sp[1].0 - sp[0].0) * (sp[2].1 - sp[0].1) - (sp[2].0 - sp[0].0) * (sp[1].1 - sp[0].1);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = sp.iter().map(|p| p.0).fold(f64::MAX, f64::min).floor().max(0.0);
                let x1 = sp.iter().map(|p| p.0).fold(f64::MIN, f64::max).ceil().min(w as f64 - 1.0);
                let y0 = sp.iter().map(|p| p.1).fold(f64::MAX, f64::min).floor().max(0.0);
                let y1 = sp.iter().map(|p| p.1).fold(f64::MIN, f64::max).ceil().min(h as f64 - 1.0);
                if x1 < x0 || y1 < y0 {
                    continue;
                }
                for y in y0 as usize..=y1 as usize {
                    for x in x0 as usize..=x1 as usize {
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
                        let mut alpha = 1.0f32;
                        let s = (b0 * sp[0].3 + b1 * sp[1].3 + b2 * sp[2].3) / iz;
                        let u = (b0 * sp[0].4 + b1 * sp[1].4 + b2 * sp[2].4) / iz;
                        let k: [f32; 4] = std::array::from_fn(|i| ((b0 * sp[0].5[i] + b1 * sp[1].5[i] + b2 * sp[2].5[i]) / iz) as f32);
                        let (s, u) = (s.clamp(0.0, 0.9999) as f32, u.clamp(0.0, 0.9999) as f32);
                        let mut ch: [f32; 3];
                        if let Some(tb) = lookup {
                            let ti = (u * tex.height as f32) as usize * tex.width as usize + (s * tex.width as f32) as usize;
                            let (i, ta) = match tex.format {
                                TexFormat::AlphaIntensity88 => (tex.pixels[2 * ti] as usize, tex.pixels[2 * ti + 1] as f32 / 255.0),
                                _ => (tex.pixels[ti] as usize, 1.0),
                            };
                            if (keyed && i == 0) || ta <= 0.0 {
                                continue;
                            }
                            alpha = k[3] * ta;
                            let row = ((k[0] * 255.0 / 4.0) as usize).min(63);
                            let c = sc.textures.get(tb + i / 64).map_or(0xff00ff, |t| texel(t, ((i % 64) as f32 + 0.5) / t.width as f32, (row as f32 + 0.5) / t.height as f32));
                            ch = [(c >> 16) & 255, (c >> 8) & 255, c & 255].map(|v| v as f32);
                        } else {
                            let c = texel(tex, s, u);
                            let t = [(c >> 16) & 255, (c >> 8) & 255, c & 255];
                            ch = std::array::from_fn(|i| t[i] as f32 * k[i]);
                        }
                        if let (Some(f), None) = (fog, lookup) {
                            let wi = (0..64).find(|&i| Fog::index_to_w(i) >= z).unwrap_or(63);
                            let a = f.table[wi] as f32 / 255.0;
                            let fc = [(f.color >> 16) & 255, (f.color >> 8) & 255, f.color & 255];
                            for i in 0..3 {
                                ch[i] += (fc[i] as f32 - ch[i]) * a;
                            }
                        }
                        if blended {
                            let o = out[y * w + x];
                            let d = [(o >> 16) & 255, (o >> 8) & 255, o & 255];
                            for i in 0..3 {
                                ch[i] = d[i] as f32 + (ch[i] - d[i] as f32) * alpha;
                            }
                        } else {
                            zb[y * w + x] = z;
                        }
                        out[y * w + x] = (ch[0] as u32) << 16 | (ch[1] as u32) << 8 | ch[2] as u32;
                    }
                }
                }
            }
        }
    }
    out
}
