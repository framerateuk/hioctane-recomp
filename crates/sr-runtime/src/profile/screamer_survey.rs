//! Stage 3 survey (diagnostics): `SR_S1_SURVEY=<game frame>` logs Screamer's world grid once, at that frame of
//! the frame timer: the cells (row table at the program's `ROWS` pointer, `(c + 100000h) >> 13` as in Rally),
//! each cell's 28h-byte header, and the first objects of its two lists, as raw dwords, to compare with Rally's
//! layout (`docs/re/native/world.md`).

use crate::Machine;
use crate::mem;

/// The link address of the row table pointer, set by the profile.
pub static ROWS_PTR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn frame_wanted() -> Option<u64> {
    static WANT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *WANT.get_or_init(|| std::env::var("SR_S1_SURVEY").ok().and_then(|v| v.parse().ok()))
}

fn dwords(at: u32, n: u32) -> String {
    (0..n).map(|i| format!("{:08x}", unsafe { mem::rd32(at + 4 * i) })).collect::<Vec<_>>().join(" ")
}

/// Called at every frame timer pass; `rows_ptr` = the link address of the row table pointer.
pub fn frame(m: &Machine, rows_ptr: u32) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let Some(want) = frame_wanted() else { return };
    if FRAMES.fetch_add(1, Ordering::Relaxed) + 1 != want {
        return;
    }
    let rows = unsafe { mem::rd32(m.img.link(rows_ptr)) };
    crate::info!("survey: frame {want}, row table at {rows:#x} ({})", m.where_(rows));
    if rows == 0 || rows == u32::MAX || !mem::readable(rows, 1024) {
        crate::info!("survey: no row table");
        return;
    }
    let (mut cells, mut shown, mut objs) = (0u32, 0u32, [0u64; 2]);
    let mut models = std::collections::BTreeMap::<u32, u32>::new();
    for r in 0..256u32 {
        let row = unsafe { mem::rd32(rows + 4 * r) };
        if row as i32 <= 0 || !mem::readable(row, 1024) {
            continue;
        }
        for c in 0..256u32 {
            let cell = unsafe { mem::rd32(row + 4 * c) };
            if cell as i32 <= 0 || !mem::readable(cell, 0x28) {
                continue;
            }
            cells += 1;
            let (n0, n1) = unsafe { (mem::rd32(cell + 0x14), mem::rd32(cell + 0x18)) };
            if n0 < 10000 && n1 < 10000 {
                objs[0] += n0 as u64;
                objs[1] += n1 as u64;
                for (list, n) in [(0u32, n0), (1, n1)] {
                    let base = unsafe { mem::rd32(cell + 4 * list) };
                    if base == 0 || !mem::readable(base, n * 0x40) {
                        continue;
                    }
                    for i in 0..n {
                        *models.entry(unsafe { mem::rd32(base + i * 0x40) }).or_default() += 1;
                    }
                }
            }
            if shown < 24 {
                shown += 1;
                crate::info!("survey: cell ({r},{c}) at {cell:#x}: {}", dwords(cell, 10));
                for list in 0..2u32 {
                    let (base, n) = unsafe { (mem::rd32(cell + 4 * list), mem::rd32(cell + 0x14 + 4 * list)) };
                    for i in 0..n.min(2) {
                        let o = base + i * 0x40;
                        if mem::readable(o, 0x40) {
                            crate::info!("survey:   list {list} object {i} at {o:#x}: {}", dwords(o, 16));
                        }
                    }
                }
                let (vis, nv) = unsafe { (mem::rd32(cell + 0x10), mem::rd32(cell + 0x24)) };
                if nv > 0 && nv < 1000 && mem::readable(vis, 0x20) {
                    crate::info!("survey:   +10h list ({nv}) at {vis:#x}: {}", dwords(vis, 8));
                }
            }
        }
    }
    crate::info!("survey: {cells} cells, list 0: {} objects, list 1: {} objects", objs[0], objs[1]);
    let top: Vec<String> = models.iter().take(40).map(|(k, v)| format!("{k:#x}x{v}")).collect();
    crate::info!("survey: object +0 values (first 40 of {}): {}", models.len(), top.join(" "));
    let max_model = models.keys().copied().filter(|&k| k < 0x10000).max().unwrap_or(0);
    dump_models(m, max_model);
    if std::env::var_os("SR_S1_SURVEY_SCAN").is_some() {
        model_tables(m, max_model);
    }
}

/// Models (stage 3): the model pointer table at the program's `MODELS` pointer, read with Rally's layout
/// (`docs/re/native/world.md`): model +14h part count, +18h + 4 i part data offset; part +1Ch vertex list
/// (int16 x, y, z, ended by x = 7FFFh), +28h 16 polygon orders (int16 offsets from the part, ended by <= 0);
/// polygon +04h material word, +06h vertex count.
fn dump_models(m: &Machine, n: u32) {
    let at = MODELS_PTR.load(std::sync::atomic::Ordering::Relaxed);
    if at == 0 {
        return;
    }
    let t = unsafe { mem::rd32(m.img.link(at)) };
    crate::info!("survey: model table pointer {at:#x} -> {t:#x}");
    if !mem::readable(t, 4 * (n + 1)) {
        return;
    }
    let mut parts = std::collections::BTreeMap::<u32, u32>::new();
    let mut nverts = std::collections::BTreeMap::<u32, u32>::new();
    let mut mats = std::collections::BTreeMap::<u32, u32>::new();
    let mut flags = std::collections::BTreeMap::<u32, u32>::new();
    let (mut polys, mut verts, mut bad) = (0u64, 0u64, 0u32);
    for i in 0..=n {
        let md = unsafe { mem::rd32(t + 4 * i) };
        if md < 0x10000 || !mem::readable(md, 0x60) {
            bad += 1;
            continue;
        }
        let np = unsafe { mem::rd32(md + 0x14) };
        *parts.entry(np).or_default() += 1;
        if i < 4 {
            crate::info!("survey: model {i} at {md:#x}: {}", dwords(md, 24));
        }
        for k in 0..np.min(16) {
            let off = unsafe { mem::rd32(md + 0x18 + 4 * k) };
            if off == 0 || off > 0x100000 || !mem::readable(md + off, 0x70) {
                bad += 1;
                continue;
            }
            let pd = md + off;
            *flags.entry(unsafe { mem::rd32(pd + 0x18) }).or_default() += 1;
            let vl = md + unsafe { mem::rd32(pd + 0x1c) };
            let mut nv = 0u32;
            while nv < 4096 && mem::readable(vl + 6 * nv, 6) && unsafe { mem::rd16(vl + 6 * nv) } != 0x7fff {
                nv += 1;
            }
            verts += nv as u64;
            if i < 4 && k < 2 {
                crate::info!("survey:   part {k} at {pd:#x} (+{off:#x}), {nv} vertices: {}", dwords(pd, 28));
                let name: String = (0..16u32)
                    .map(|j| unsafe { mem::rd8(pd + 0x68 + j) })
                    .take_while(|&b| b != 0)
                    .map(|b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
                    .collect();
                crate::info!("survey:   part {k} name at +68h: {name:?}");
            }
            let mut seen = std::collections::BTreeSet::<u32>::new();
            for o in 0..16u32 {
                let ord = pd + unsafe { mem::rd32(pd + 0x28 + 4 * o) };
                if !mem::readable(ord, 2) {
                    continue;
                }
                for j in 0..2048u32 {
                    if !mem::readable(ord + 2 * j, 2) {
                        break;
                    }
                    let po = unsafe { mem::rd16(ord + 2 * j) } as i16;
                    if po <= 0 {
                        break;
                    }
                    seen.insert(po as u32);
                }
            }
            for (j, &po) in seen.iter().enumerate() {
                let pr = pd + po;
                if !mem::readable(pr, 0x20) {
                    continue;
                }
                polys += 1;
                let (mat, cnt) = unsafe { (mem::rd16(pr + 4) as u32, mem::rd16(pr + 6) as u32) };
                *nverts.entry(cnt).or_default() += 1;
                *mats.entry(mat).or_default() += 1;
                if i < 4 && k < 2 && j < 4 {
                    crate::info!("survey:     polygon +{po:#x}: {}", dwords(pr, 10));
                }
            }
        }
    }
    let top = |b: &std::collections::BTreeMap<u32, u32>, n: usize| {
        let mut v: Vec<_> = b.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(n).map(|(k, c)| format!("{k:#x}x{c}")).collect::<Vec<_>>().join(" ")
    };
    crate::info!("survey: models 0..={n}: {bad} bad, part counts {}, {verts} vertices, {polys} polygons", top(&parts, 12));
    crate::info!("survey: polygon vertex counts {}", top(&nverts, 12));
    crate::info!("survey: polygon material words ({} distinct) {}", mats.len(), top(&mats, 24));
    crate::info!("survey: part flags {}", top(&flags, 12));
    let mt = unsafe { mem::rd32(m.img.link(at + 4)) };
    crate::info!("survey: material table pointer {:#x} -> {mt:#x}", at + 4);
    let groups: std::collections::BTreeSet<u32> = mats.keys().map(|w| w & !0xf).collect();
    if mem::readable(mt + 0x1630, 0x60) {
        crate::info!("survey: material block +1630h: {}", dwords(mt + 0x1630, 24));
        let mut n = 0u32;
        while n < 4096 && mem::readable(mt + 16 * n, 16) && unsafe { mem::rd32(mt + 16 * n) } != 0 {
            n += 1;
        }
        crate::info!("survey: material directory: {n} entries before a zero type; entry {n}: {}", dwords(mt + 16 * n, 8));
        for k in [0u32, 1, 2, 0x38] {
            let fl = mt + unsafe { mem::rd32(mt + 16 * k + 4) };
            if mem::readable(fl, 12) {
                let first = unsafe { mem::rd32(fl) };
                crate::info!("survey: material {k} frame list at {fl:#x}: {}; +first {:#x}: {}", dwords(fl, 3), mt + first,
                    if mem::readable(mt + first, 32) { dwords(mt + first, 8) } else { "-".into() });
            }
        }
        let region = mem::readable_region(mt);
        crate::info!("survey: material block region {region:x?}");
        if let (Some((lo, hi)), Ok(dir)) = (region, std::env::var("SR_S1_SURVEY_DUMP")) {
            let data = unsafe { mem::slice(mt, hi - mt) }.to_vec();
            let pal: Vec<u8> = crate::vga::palette().iter().flatten().copied().collect();
            let _ = std::fs::write(format!("{dir}\\materials.bin"), &data);
            let _ = std::fs::write(format!("{dir}\\palette.bin"), &pal);
            crate::info!("survey: wrote {} bytes from {mt:#x} (region from {lo:#x}) and the palette to {dir}", data.len());
        }
    }
    for g in groups.iter().take(6) {
        if mem::readable(mt + g, 0x20) {
            let low: Vec<String> = mats.keys().filter(|w| *w & !0xf == *g).map(|w| format!("{:x}", w & 0xf)).collect();
            crate::info!("survey:   material {g:#x} (low {}): {}", low.join(","), dwords(mt + g, 8));
        }
    }
}

/// The link address of the model table pointer, set by the profile.
pub static MODELS_PTR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Globals (dwords in the program's data objects) that point to an array of at least `n + 1` pointers into
/// readable memory: candidates for the model pointer table (Rally: [147390], ended by -1).
fn model_tables(m: &Machine, n: u32) {
    let mut found = 0;
    for o in m.img.objects.iter().filter(|o| !o.code) {
        for off in (0..o.size.saturating_sub(4)).step_by(4) {
            let g = o.addr + off;
            let t = unsafe { mem::rd32(g) };
            if t < 0x10000 || !mem::readable(t, 4 * (n + 2)) {
                continue;
            }
            let ok = (0..=n).all(|i| {
                let p = unsafe { mem::rd32(t + 4 * i) };
                p > 0x10000 && p != u32::MAX && mem::readable(p, 0x40)
            });
            if !ok {
                continue;
            }
            let end = unsafe { mem::rd32(t + 4 * (n + 1)) };
            found += 1;
            if found > 12 {
                return;
            }
            crate::info!(
                "survey: model table candidate: global link {:#x} -> {t:#x} ({} pointers checked, next {end:#x})",
                m.img.to_link(g).unwrap_or(0),
                n + 1
            );
            for i in 0..3 {
                let p = unsafe { mem::rd32(t + 4 * i) };
                crate::info!("survey:   model {i} at {p:#x}: {}", dwords(p, 32));
            }
        }
    }
}
