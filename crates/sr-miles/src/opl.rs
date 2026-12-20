//! The OPL3 FM chip: Nuked OPL3 (LGPL-2.1+, `csrc/`) behind the Sound Blaster's ports.
//!
//! Ports as on a Sound Blaster Pro 2 / 16 at 220h and the AdLib ports: 388h-38Bh and
//! base+0..3 = register bank 0 address/data, bank 1 address/data; base+8/9 = bank 0.
//! Nuked has no timers, so the status register (the drivers' detection test: start
//! timer 1, wait, expect status C0h) is modelled here on the interpreter's clock.

use std::ffi::c_void;

unsafe extern "C" {
    fn sr_opl3_new(rate: u32) -> *mut c_void;
    fn sr_opl3_free(chip: *mut c_void);
    fn OPL3_WriteReg(chip: *mut c_void, reg: u16, v: u8);
    fn OPL3_GenerateResampled(chip: *mut c_void, buf: *mut i16);
}

pub struct Opl3 {
    chip: *mut c_void,
    /// Latched register index per bank (bank 1 = 100h..1FFh).
    index: [u16; 2],
    t1: u8,
    t2: u8,
    /// Timer control (register 04h): start bits 0/1, masks 5/6.
    ctrl: u8,
    /// Expiry times (ns of the interpreter's clock) of running timers.
    t1_end: Option<u64>,
    t2_end: Option<u64>,
    status: u8,
    pub writes: u64,
}

// The chip is only touched by its owner.
unsafe impl Send for Opl3 {}

impl Opl3 {
    pub fn new(rate: u32) -> Opl3 {
        let chip = unsafe { sr_opl3_new(rate) };
        assert!(!chip.is_null(), "OPL3: out of memory");
        Opl3 { chip, index: [0; 2], t1: 0, t2: 0, ctrl: 0, t1_end: None, t2_end: None, status: 0, writes: 0 }
    }

    /// Is `port` one of the chip's (any Sound Blaster base 2x0h, or 388h)?
    fn decode(port: u16) -> Option<(usize, bool)> {
        let (bank, data) = match port {
            0x388..=0x38b => (((port >> 1) & 1) as usize, port & 1 == 1),
            p if (0x200..=0x2ff).contains(&p) => match p & 0x0f {
                0..=3 => (((p >> 1) & 1) as usize, p & 1 == 1),
                8 | 9 => (0, p & 1 == 1),
                _ => return None,
            },
            _ => return None,
        };
        Some((bank, data))
    }

    fn update_timers(&mut self, now: u64) {
        if let Some(t) = self.t1_end
            && now >= t
        {
            if self.ctrl & 0x40 == 0 {
                self.status |= 0xc0;
            }
            self.t1_end = Some(t + (256 - self.t1 as u64) * 80_000);
        }
        if let Some(t) = self.t2_end
            && now >= t
        {
            if self.ctrl & 0x20 == 0 {
                self.status |= 0xa0;
            }
            self.t2_end = Some(t + (256 - self.t2 as u64) * 320_000);
        }
    }

    pub fn read(&mut self, port: u16, now: u64) -> Option<u8> {
        let (bank, data) = Self::decode(port)?;
        if data || bank != 0 {
            return Some(0xff);
        }
        self.update_timers(now);
        Some(self.status)
    }

    /// A port write; false if the port is not the chip's.
    pub fn write(&mut self, port: u16, v: u8, now: u64) -> bool {
        let Some((bank, data)) = Self::decode(port) else { return false };
        if !data {
            self.index[bank] = v as u16 | if bank == 1 { 0x100 } else { 0 };
            return true;
        }
        let reg = self.index[bank];
        match reg {
            0x02 => self.t1 = v,
            0x03 => self.t2 = v,
            0x04 => {
                if v & 0x80 != 0 {
                    self.status = 0;
                } else {
                    self.ctrl = v;
                    self.t1_end = (v & 1 != 0).then(|| now + (256 - self.t1 as u64) * 80_000);
                    self.t2_end = (v & 2 != 0).then(|| now + (256 - self.t2 as u64) * 320_000);
                }
            }
            _ => {}
        }
        self.reg(reg, v);
        true
    }

    /// Write a register directly (bank 1 = 100h..1FFh).
    pub fn reg(&mut self, reg: u16, v: u8) {
        self.writes += 1;
        unsafe { OPL3_WriteReg(self.chip, reg, v) };
    }

    /// One stereo frame at the rate given to `new`.
    pub fn frame(&mut self) -> (i16, i16) {
        let mut b = [0i16; 2];
        unsafe { OPL3_GenerateResampled(self.chip, b.as_mut_ptr()) };
        (b[0], b[1])
    }
}

impl Drop for Opl3 {
    fn drop(&mut self) {
        unsafe { sr_opl3_free(self.chip) };
    }
}
