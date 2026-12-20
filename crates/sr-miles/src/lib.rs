//! Miles Sound System (AIL 3) music for the runtime: the game's XMIDI played by AIL's
//! sequencer through the game's own FM driver (`SBPRO2.MDI` / `OPL3.MDI` / `ADLIB*.MDI`),
//! the driver run in a real-mode interpreter, its OPL writes into Nuked OPL3.
//!
//! Platform independent (no Windows code), so the music can be rendered and checked
//! on any host (`examples/xmi2wav.rs`).

pub mod mdi;
pub mod opl;
pub mod real;
pub mod xmidi;

pub use xmidi::{Driver, Prefs};

/// The music: the sequencer, driven at its service rate while audio is rendered.
pub struct Music {
    pub drv: Driver,
    rate: u32,
    service_hz: u32,
    /// Output frames until the next service tick (fixed point: frames * service rate).
    tick_acc: u64,
    pub gain: f32,
}

impl Music {
    pub fn new(driver_image: &[u8], files: mdi::Files, rate: u32, prefs: Prefs) -> Result<Music, String> {
        let m = mdi::Mdi::install(driver_image, files, rate, prefs.default_bend_range as u8, prefs.default_volume as u8)?;
        Ok(Music { drv: Driver::new(m, prefs), rate, service_hz: prefs.service_rate.max(1) as u32, tick_acc: 0, gain: 1.0 })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Render interleaved stereo frames (-1..1), running the sequencer at its service rate.
    pub fn render(&mut self, out: &mut [f32]) {
        let hz = self.service_hz as u64;
        for f in out.chunks_exact_mut(2) {
            if self.tick_acc < hz {
                self.drv.serve();
                self.tick_acc += self.rate as u64;
            }
            self.tick_acc -= hz;
            let (l, r) = self.drv.mdi.frame();
            f[0] = l as f32 / 32768.0 * self.gain;
            f[1] = r as f32 / 32768.0 * self.gain;
        }
    }
}
