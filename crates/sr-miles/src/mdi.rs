//! A Miles AIL 3 `.MDI` driver, run in the real-mode interpreter.
//!
//! Installed as AIL 3's `AIL_install_MDI_driver_file` does (`XMI_construct_MDI_driver`:
//! DRV_INIT, DRV_GET_INFO for the DDT / DST, the GTL file name, DRV_VERIFY_IO with the
//! Sound Blaster's I/O parameters, DRV_INIT_DEV, MDI_INIT_INS_MGR, then General MIDI
//! defaults on every channel). The driver's calls go through its own int 66h dispatcher
//! (VDI_HDR.this_ISR): AX = function, BX = driver number, CX / DX / SI / DI = arguments;
//! results come back in the same registers.

use crate::opl::Opl3;
use crate::real::{self, Bus, Cpu};

pub const DRV_INIT: u16 = 0x300;
pub const DRV_GET_INFO: u16 = 0x301;
pub const DRV_SERVE: u16 = 0x302;
pub const DRV_VERIFY_IO: u16 = 0x304;
pub const DRV_INIT_DEV: u16 = 0x305;
pub const DRV_SHUTDOWN_DEV: u16 = 0x306;
pub const MDI_INIT_INS_MGR: u16 = 0x501;
pub const MDI_MIDI_XMIT: u16 = 0x502;
pub const MDI_INSTALL_T_SET: u16 = 0x503;

/// Where things live in the interpreter's memory.
const DRV_SEG: u16 = 0x1000;
const STACK_SEG: u16 = 0x9000;
/// The return address of every driver call (an `int` frame pointing here ends the run).
const STOP: (u16, u16) = (0xf000, 0x0000);
const BUDGET: u64 = 50_000_000;

/// Files the driver may open (by DOS name, upper case, no directory): name -> bytes.
pub type Files = Vec<(String, Vec<u8>)>;

struct DrvBus {
    opl: Opl3,
    files: Files,
    /// DOS handles: (file index, position).
    open: Vec<Option<(usize, usize)>>,
    pub log: Vec<String>,
}

impl Bus for DrvBus {
    fn inb(&mut self, port: u16, now: u64) -> u8 {
        self.opl.read(port, now).unwrap_or(0xff)
    }

    fn outb(&mut self, port: u16, v: u8, now: u64) {
        if !self.opl.write(port, v, now) && self.log.len() < 64 {
            self.log.push(format!("out {port:03x}h, {v:02x}h"));
        }
    }

    fn int(&mut self, n: u8, cpu: &mut Cpu) -> bool {
        if n != 0x21 {
            return false;
        }
        let ah = (cpu.r[real::AX] >> 8) as u8;
        // `int` runs inline (no frame is pushed): CF is set in the live flags
        match ah {
            0x3d => {
                let name = cpu.cstr(Cpu::lin(cpu.s[real::DS], cpu.r[real::DX]));
                let base = name.rsplit(['\\', '/', ':']).next().unwrap_or("").to_ascii_uppercase();
                match self.files.iter().position(|(n, _)| *n == base) {
                    Some(i) => {
                        let h = match self.open.iter().position(Option::is_none) {
                            Some(h) => h,
                            None => {
                                self.open.push(None);
                                self.open.len() - 1
                            }
                        };
                        self.open[h] = Some((i, 0));
                        cpu.r[real::AX] = (h + 5) as u16;
                        cpu.flags &= !1;
                    }
                    None => {
                        self.log.push(format!("open \"{name}\": not found"));
                        cpu.r[real::AX] = 2;
                        cpu.flags |= 1;
                    }
                }
            }
            0x3e => {
                let h = (cpu.r[real::BX] as usize).wrapping_sub(5);
                if let Some(slot) = self.open.get_mut(h) {
                    *slot = None;
                }
                cpu.flags &= !1;
            }
            0x3f => {
                let h = (cpu.r[real::BX] as usize).wrapping_sub(5);
                let Some(Some((i, pos))) = self.open.get(h).copied() else {
                    cpu.r[real::AX] = 6;
                    cpu.flags |= 1;
                    return true;
                };
                let data = &self.files[i].1;
                let n = (cpu.r[real::CX] as usize).min(data.len().saturating_sub(pos));
                let dst = Cpu::lin(cpu.s[real::DS], cpu.r[real::DX]);
                for k in 0..n {
                    cpu.wb(dst + k as u32, data[pos + k]);
                }
                self.open[h] = Some((i, pos + n));
                cpu.r[real::AX] = n as u16;
                cpu.flags &= !1;
            }
            0x42 => {
                let h = (cpu.r[real::BX] as usize).wrapping_sub(5);
                let Some(Some((i, pos))) = self.open.get(h).copied() else {
                    cpu.r[real::AX] = 6;
                    cpu.flags |= 1;
                    return true;
                };
                let off = ((cpu.r[real::CX] as u32) << 16 | cpu.r[real::DX] as u32) as i32 as i64;
                let len = self.files[i].1.len() as i64;
                let new = match cpu.r[real::AX] as u8 {
                    0 => off,
                    1 => pos as i64 + off,
                    _ => len + off,
                }
                .max(0) as usize;
                self.open[h] = Some((i, new));
                cpu.r[real::AX] = new as u16;
                cpu.r[real::DX] = (new >> 16) as u16;
                cpu.flags &= !1;
            }
            _ => {
                self.log.push(format!("int 21h ah={ah:02x}h not served"));
                cpu.flags |= 1;
            }
        }
        true
    }
}

pub struct Mdi {
    cpu: Cpu,
    bus: DrvBus,
    isr: u16,
    pub name: String,
    /// The driver's DST (linear): library_directory[128], GTL_filename[128], MIDI_data[512].
    dst: u32,
    pub gtl_suffix: String,
    pub service_rate: i16,
    pub calls: u64,
}

impl Mdi {
    /// Load and initialise `image` (an AIL3MDI driver). `files`: the GTL file(s) it may open.
    /// `bend_range` / `default_volume`: the application's AIL preferences.
    pub fn install(image: &[u8], files: Files, rate: u32, bend_range: u8, default_volume: u8) -> Result<Mdi, String> {
        if image.len() < 0x40 || &image[..7] != b"AIL3MDI" {
            return Err("not an AIL3MDI driver".into());
        }
        let mut cpu = Cpu::new();
        let base = Cpu::lin(DRV_SEG, 0) as usize;
        cpu.mem[base..base + image.len()].copy_from_slice(image);
        let hdr = base as u32;
        cpu.ww(hdr + 0x30, 0); // busy
        cpu.ww(hdr + 0x32, 0); // driver_num
        cpu.ww(hdr + 0x36, STOP.1 + 0x10); // prev_ISR (never taken for our own calls)
        cpu.ww(hdr + 0x38, STOP.0);
        let isr = cpu.rw(hdr + 0x34);
        let name = if u32::from_le_bytes(image[8..12].try_into().unwrap()) >= 0x112 { cpu.cstr(hdr + 0xba) } else { String::new() };
        let bus = DrvBus { opl: Opl3::new(rate), files, open: Vec::new(), log: Vec::new() };
        let mut m = Mdi { cpu, bus, isr, name, dst: 0, gtl_suffix: String::new(), service_rate: 0, calls: 0 };

        m.call(DRV_INIT, [0; 4])?;
        m.service_rate = m.cpu.rw(hdr + 0x2e) as i16;
        let info = m.call(DRV_GET_INFO, [0; 4])?;
        let ddt = Cpu::lin(info[3], info[0]);
        m.dst = Cpu::lin(info[2], info[1]);
        let suffix = m.cpu.far(ddt + 4);
        m.gtl_suffix = if suffix != 0 { m.cpu.cstr(suffix) } else { String::new() };
        // GTL_filename = AIL's prefix ("SAMPLE", the default) + the driver's suffix
        let gtl = format!("SAMPLE{}", m.gtl_suffix);
        for (i, b) in gtl.bytes().chain([0]).enumerate() {
            m.cpu.wb(m.dst + 128 + i as u32, b);
        }
        m.cpu.wb(m.dst, 0);
        // I/O parameters: a Sound Blaster 16 at 220h, IRQ 7, DMA 1 / 5 (DOSBox's)
        for (i, v) in [0x220u16, 7, 1, 5].into_iter().enumerate() {
            m.cpu.ww(hdr + 0x16 + 2 * i as u32, v);
        }
        for i in 0..16 {
            m.cpu.wb(hdr + 0x1e + i, 0);
        }
        let found = m.call(DRV_VERIFY_IO, [0; 4])?;
        if found[0] == 0 {
            return Err(format!("{}: no hardware found by the driver", m.name));
        }
        m.call(DRV_INIT_DEV, [0; 4])?;
        let ins = m.call(MDI_INIT_INS_MGR, [0; 4])?;
        if ins[0] == 0 {
            return Err(format!("{}: instrument manager failed ({gtl})", m.name));
        }
        // init_mdi_defaults: General MIDI defaults on every channel
        for ch in 0..16u8 {
            let msgs: [(u8, u8, u8); 15] = [
                (0xb0, 114, 0),
                (0xc0, 0, 0),
                (0xe0, 0, 0x40),
                (0xb0, 112, 0),
                (0xb0, 1, 0),
                (0xb0, 7, default_volume),
                (0xb0, 10, 64),
                (0xb0, 11, 127),
                (0xb0, 64, 0),
                (0xb0, 91, 40),
                (0xb0, 93, 0),
                (0xb0, 100, 0),
                (0xb0, 101, 0),
                (0xb0, 38, 0),
                (0xb0, 6, bend_range),
            ];
            let mut buf = Vec::new();
            for (st, d1, d2) in msgs {
                buf.push(st | ch);
                buf.push(d1);
                if st != 0xc0 {
                    buf.push(d2);
                }
            }
            m.xmit(&buf, msgs.len() as u16)?;
        }
        Ok(m)
    }

    /// One VDI call: returns AX, BX, CX, DX, SI, DI.
    pub fn call(&mut self, func: u16, args: [u16; 4]) -> Result<[u16; 6], String> {
        self.calls += 1;
        let c = &mut self.cpu;
        c.r[real::AX] = func;
        c.r[real::BX] = 0;
        c.r[real::CX] = args[0];
        c.r[real::DX] = args[1];
        c.r[real::SI] = args[2];
        c.r[real::DI] = args[3];
        c.s[real::SS] = STACK_SEG;
        c.r[real::SP] = 0xfffe;
        c.s[real::DS] = DRV_SEG;
        c.s[real::ES] = DRV_SEG;
        // an int frame: FLAGS, CS, IP of the stop address
        let flags = c.flags | 0x0200;
        c.flags = (c.flags & !0x0200) | 0x0002;
        c.push(flags);
        c.push(STOP.0);
        c.push(STOP.1);
        c.s[real::CS] = DRV_SEG;
        c.ip = self.isr;
        c.run(&mut self.bus, STOP, BUDGET).map_err(|e| format!("{} call {func:03x}h: {e}", self.name))?;
        let r = &self.cpu.r;
        Ok([r[real::AX], r[real::BX], r[real::CX], r[real::DX], r[real::SI], r[real::DI]])
    }

    /// MDI_MIDI_XMIT: `count` messages (packed status, data bytes) through the DST buffer.
    pub fn xmit(&mut self, data: &[u8], count: u16) -> Result<(), String> {
        let n = data.len().min(512);
        for (i, &b) in data[..n].iter().enumerate() {
            self.cpu.wb(self.dst + 256 + i as u32, b);
        }
        self.call(MDI_MIDI_XMIT, [count, 0, 0, 0]).map(|_| ())
    }

    /// MDI_INSTALL_T_SET with a sequence's TIMB chunk (from its tag). Ok(false) = a timbre failed.
    pub fn install_timbres(&mut self, timb: &[u8]) -> Result<bool, String> {
        let n = timb.len().min(512);
        for i in 0..512u32 {
            self.cpu.wb(self.dst + 256 + i, if (i as usize) < n { timb[i as usize] } else { 0 });
        }
        let r = self.call(MDI_INSTALL_T_SET, [0; 4])?;
        Ok(r[0] != 0)
    }

    pub fn serve(&mut self) -> Result<(), String> {
        self.call(DRV_SERVE, [0; 4]).map(|_| ())
    }

    pub fn frame(&mut self) -> (i16, i16) {
        self.bus.opl.frame()
    }

    pub fn opl_writes(&self) -> u64 {
        self.bus.opl.writes
    }

    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.bus.log)
    }
}

impl Drop for Mdi {
    fn drop(&mut self) {
        let _ = self.call(DRV_SHUTDOWN_DEV, [0; 4]);
    }
}
