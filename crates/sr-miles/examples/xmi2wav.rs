//! Render one XMIDI piece through a Miles .MDI driver to a WAV file.
//!
//!   cargo run --release -p sr-miles --example xmi2wav -- SBPRO2.MDI SAMPLE.OPL MUSIC.DAT INDEX SECONDS OUT.wav
//!
//! MUSIC.DAT may hold several XMIDI files one after another (Hi-Octane): INDEX picks the
//! INDEX-th "FORM....XDIR" in it (sequence 0 of that file).
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 7 {
        eprintln!("usage: xmi2wav DRIVER.MDI GTL MUSIC INDEX SECONDS OUT.wav");
        std::process::exit(2);
    }
    let drv = std::fs::read(&a[1]).unwrap();
    let gtl = std::fs::read(&a[2]).unwrap();
    let music = std::fs::read(&a[3]).unwrap();
    let index: usize = a[4].parse().unwrap();
    let secs: f32 = a[5].parse().unwrap();
    let gtl_name = std::path::Path::new(&a[2]).file_name().unwrap().to_string_lossy().to_ascii_uppercase();
    let starts: Vec<usize> = (0..music.len().saturating_sub(12)).filter(|&p| &music[p..p + 4] == b"FORM" && &music[p + 8..p + 12] == b"XDIR").collect();
    let file = &music[starts[index]..];
    let prefs = sr_miles::Prefs { service_rate: 120, sequences: 1, default_volume: 127, quant_advance: 1, allow_loop_branching: false, default_bend_range: 12 };
    let t0 = std::time::Instant::now();
    let mut m = match sr_miles::Music::new(&drv, vec![(gtl_name.clone(), gtl.clone()), ("SAMPLE.OPL".into(), gtl.clone()), ("SAMPLE.AD".into(), gtl)], 44100, prefs) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("install: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("driver \"{}\" GTL suffix {:?} service rate {} ({} calls, {:?})", m.drv.mdi.name, m.drv.mdi.gtl_suffix, m.drv.mdi.service_rate, m.drv.mdi.calls, t0.elapsed());
    for l in m.drv.mdi.take_log() {
        eprintln!("  {l}");
    }
    let s = m.drv.allocate_sequence().unwrap();
    let r = m.drv.init_sequence(s, file, 0);
    eprintln!("init_sequence: {r}; driver log {:?}; errors {:?}", m.drv.mdi.take_log(), m.drv.errors);
    m.drv.start_sequence(s);
    let frames = (secs * 44100.0) as usize;
    let mut buf = vec![0f32; frames * 2];
    let t1 = std::time::Instant::now();
    for chunk in buf.chunks_mut(1024) {
        m.render(chunk);
    }
    eprintln!("rendered {secs} s in {:?}; driver calls {}, OPL writes {}, triggers {:?}, errors {:?}", t1.elapsed(), m.drv.mdi.calls, m.drv.mdi.opl_writes(), m.drv.triggers, m.drv.errors);
    let mut f = std::fs::File::create(&a[6]).unwrap();
    let data: Vec<u8> = buf.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut h = Vec::new();
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&(data.len() as u32).to_le_bytes());
    f.write_all(&h).unwrap();
    f.write_all(&data).unwrap();
}
