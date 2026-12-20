//! A small real-mode 8086/80186 interpreter for Miles AIL 3 drivers (.MDI / .DIG).
//!
//! The drivers are 16-bit real-mode code that the game's AIL library called through
//! DPMI (int 66h). Here they run in their own 1 MB address space: no DOS memory of the
//! game is shared, the host passes data in and out of the driver's buffers itself.
//! Port I/O and software interrupts (DOS file calls) go to the [`Bus`]. Time is counted
//! in instructions (one = [`NS_PER_INSN`] ns), for the drivers' timing loops.

pub const MEM_SIZE: usize = 0x11_0000;
pub const NS_PER_INSN: u64 = 50;
/// An ISA port access takes about 1 us (the drivers' delay loops count on it).
const IO_INSNS: u64 = 20;

const CF: u16 = 0x0001;
const PF: u16 = 0x0004;
const AF: u16 = 0x0010;
const ZF: u16 = 0x0040;
const SF: u16 = 0x0080;
const IF: u16 = 0x0200;
const DF: u16 = 0x0400;
const OF: u16 = 0x0800;

pub const AX: usize = 0;
pub const CX: usize = 1;
pub const DX: usize = 2;
pub const BX: usize = 3;
pub const SP: usize = 4;
pub const BP: usize = 5;
pub const SI: usize = 6;
pub const DI: usize = 7;

pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;

pub trait Bus {
    fn inb(&mut self, port: u16, now_ns: u64) -> u8;
    fn outb(&mut self, port: u16, v: u8, now_ns: u64);
    /// A software interrupt; false = not handled (logged, ignored).
    fn int(&mut self, n: u8, cpu: &mut Cpu) -> bool;
}

pub struct Cpu {
    pub r: [u16; 8],
    pub s: [u16; 4],
    pub ip: u16,
    pub flags: u16,
    pub mem: Vec<u8>,
    pub insns: u64,
}

#[derive(Clone, Copy)]
enum Rm {
    Reg(u8),
    Mem(u32),
}

struct Decoded {
    md: u8,
    reg: u8,
    rm: Rm,
    /// The offset part of a memory operand (for LEA).
    ea: u16,
    /// The segment register used (for LES/LDS and far pointers).
    seg_lin: u32,
}

fn parity(v: u8) -> bool {
    v.count_ones() % 2 == 0
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Cpu {
        Cpu { r: [0; 8], s: [0; 4], ip: 0, flags: 0x0002, mem: vec![0; MEM_SIZE], insns: 0 }
    }

    pub fn now_ns(&self) -> u64 {
        self.insns * NS_PER_INSN
    }

    pub fn lin(seg: u16, off: u16) -> u32 {
        ((seg as u32) << 4) + off as u32
    }

    pub fn rb(&self, a: u32) -> u8 {
        self.mem[a as usize % MEM_SIZE]
    }
    pub fn wb(&mut self, a: u32, v: u8) {
        self.mem[a as usize % MEM_SIZE] = v;
    }
    pub fn rw(&self, a: u32) -> u16 {
        self.rb(a) as u16 | (self.rb(a + 1) as u16) << 8
    }
    pub fn ww(&mut self, a: u32, v: u16) {
        self.wb(a, v as u8);
        self.wb(a + 1, (v >> 8) as u8);
    }
    pub fn rd(&self, a: u32) -> u32 {
        self.rw(a) as u32 | (self.rw(a + 2) as u32) << 16
    }
    /// A far pointer (offset, segment) at `a` as a linear address.
    pub fn far(&self, a: u32) -> u32 {
        Self::lin(self.rw(a + 2), self.rw(a))
    }
    pub fn cstr(&self, a: u32) -> String {
        let mut s = String::new();
        let mut p = a;
        while self.rb(p) != 0 && s.len() < 256 {
            s.push(self.rb(p) as char);
            p += 1;
        }
        s
    }

    fn r8(&self, i: u8) -> u8 {
        let i = i as usize;
        if i < 4 { self.r[i] as u8 } else { (self.r[i - 4] >> 8) as u8 }
    }
    fn w8(&mut self, i: u8, v: u8) {
        let i = i as usize;
        if i < 4 {
            self.r[i] = (self.r[i] & 0xff00) | v as u16;
        } else {
            self.r[i - 4] = (self.r[i - 4] & 0x00ff) | (v as u16) << 8;
        }
    }

    fn flag(&self, f: u16) -> bool {
        self.flags & f != 0
    }
    fn setf(&mut self, f: u16, on: bool) {
        if on {
            self.flags |= f;
        } else {
            self.flags &= !f;
        }
    }

    pub fn push(&mut self, v: u16) {
        self.r[SP] = self.r[SP].wrapping_sub(2);
        let a = Self::lin(self.s[SS], self.r[SP]);
        self.ww(a, v);
    }
    pub fn pop(&mut self) -> u16 {
        let a = Self::lin(self.s[SS], self.r[SP]);
        self.r[SP] = self.r[SP].wrapping_add(2);
        self.rw(a)
    }

    fn fetch8(&mut self) -> u8 {
        let v = self.rb(Self::lin(self.s[CS], self.ip));
        self.ip = self.ip.wrapping_add(1);
        v
    }
    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8() as u16;
        lo | (self.fetch8() as u16) << 8
    }

    fn modrm(&mut self, seg_override: Option<usize>) -> Decoded {
        let b = self.fetch8();
        let md = b >> 6;
        let reg = (b >> 3) & 7;
        let rm = b & 7;
        if md == 3 {
            return Decoded { md, reg, rm: Rm::Reg(rm), ea: 0, seg_lin: 0 };
        }
        let (base, bp_based): (u16, bool) = match rm {
            0 => (self.r[BX].wrapping_add(self.r[SI]), false),
            1 => (self.r[BX].wrapping_add(self.r[DI]), false),
            2 => (self.r[BP].wrapping_add(self.r[SI]), true),
            3 => (self.r[BP].wrapping_add(self.r[DI]), true),
            4 => (self.r[SI], false),
            5 => (self.r[DI], false),
            6 if md == 0 => (0, false),
            6 => (self.r[BP], true),
            _ => (self.r[BX], false),
        };
        let disp: u16 = match md {
            0 if rm == 6 => self.fetch16(),
            1 => self.fetch8() as i8 as i16 as u16,
            2 => self.fetch16(),
            _ => 0,
        };
        let ea = base.wrapping_add(disp);
        let seg = seg_override.unwrap_or(if bp_based { SS } else { DS });
        let seg_lin = (self.s[seg] as u32) << 4;
        Decoded { md, reg, rm: Rm::Mem(seg_lin + ea as u32), ea, seg_lin }
    }

    fn get8(&self, rm: Rm) -> u8 {
        match rm {
            Rm::Reg(i) => self.r8(i),
            Rm::Mem(a) => self.rb(a),
        }
    }
    fn set8(&mut self, rm: Rm, v: u8) {
        match rm {
            Rm::Reg(i) => self.w8(i, v),
            Rm::Mem(a) => self.wb(a, v),
        }
    }
    fn get16(&self, rm: Rm) -> u16 {
        match rm {
            Rm::Reg(i) => self.r[i as usize],
            Rm::Mem(a) => self.rw(a),
        }
    }
    fn set16(&mut self, rm: Rm, v: u16) {
        match rm {
            Rm::Reg(i) => self.r[i as usize] = v,
            Rm::Mem(a) => self.ww(a, v),
        }
    }

    fn szp(&mut self, v: u32, w: bool) {
        let (mask, sign) = if w { (0xffff, 0x8000) } else { (0xff, 0x80) };
        self.setf(ZF, v & mask == 0);
        self.setf(SF, v & sign != 0);
        self.setf(PF, parity(v as u8));
    }

    /// ALU operation 0..7 = ADD OR ADC SBB AND SUB XOR CMP; returns the result (CMP: unchanged a).
    fn alu(&mut self, op: u8, a: u32, b: u32, w: bool) -> u32 {
        let (mask, sign) = if w { (0xffffu32, 0x8000u32) } else { (0xff, 0x80) };
        let c = self.flag(CF) as u32;
        let r = match op {
            0 | 2 => {
                let cin = if op == 2 { c } else { 0 };
                let r = a + b + cin;
                self.setf(CF, r > mask);
                self.setf(AF, (a ^ b ^ r) & 0x10 != 0);
                self.setf(OF, (a ^ r) & (b ^ r) & sign != 0);
                r & mask
            }
            3 | 5 | 7 => {
                let cin = if op == 3 { c } else { 0 };
                let r = a.wrapping_sub(b).wrapping_sub(cin) & mask;
                self.setf(CF, (b + cin) > a);
                self.setf(AF, (a ^ b ^ r) & 0x10 != 0);
                self.setf(OF, (a ^ b) & (a ^ r) & sign != 0);
                r
            }
            1 | 4 | 6 => {
                let r = match op {
                    1 => a | b,
                    4 => a & b,
                    _ => a ^ b,
                } & mask;
                self.setf(CF, false);
                self.setf(OF, false);
                self.setf(AF, false);
                r
            }
            _ => unreachable!(),
        };
        self.szp(r, w);
        if op == 7 { a } else { r }
    }

    fn incdec(&mut self, a: u32, dec: bool, w: bool) -> u32 {
        let cf = self.flag(CF);
        let r = self.alu(if dec { 5 } else { 0 }, a, 1, w);
        self.setf(CF, cf);
        r
    }

    /// Shift / rotate group: 0 ROL 1 ROR 2 RCL 3 RCR 4 SHL 5 SHR 6 SAL 7 SAR.
    fn shift(&mut self, op: u8, v: u32, count: u8, w: bool) -> u32 {
        let bits = if w { 16 } else { 8 };
        let mask = if w { 0xffffu32 } else { 0xff };
        let sign = 1u32 << (bits - 1);
        let n = (count & 0x1f) as u32;
        if n == 0 {
            return v;
        }
        let mut r = v & mask;
        match op {
            0 => {
                for _ in 0..n {
                    let hi = r & sign != 0;
                    r = ((r << 1) | hi as u32) & mask;
                }
                self.setf(CF, r & 1 != 0);
                self.setf(OF, ((r & sign != 0) as u32 ^ (r & 1)) != 0);
            }
            1 => {
                for _ in 0..n {
                    let lo = r & 1;
                    r = (r >> 1) | (lo << (bits - 1));
                }
                self.setf(CF, r & sign != 0);
                self.setf(OF, ((r ^ (r << 1)) & sign) != 0);
            }
            2 => {
                for _ in 0..n {
                    let hi = r & sign != 0;
                    r = ((r << 1) | self.flag(CF) as u32) & mask;
                    self.setf(CF, hi);
                }
                self.setf(OF, ((r & sign != 0) as u32 ^ self.flag(CF) as u32) != 0);
            }
            3 => {
                for _ in 0..n {
                    let lo = r & 1 != 0;
                    r = (r >> 1) | ((self.flag(CF) as u32) << (bits - 1));
                    self.setf(CF, lo);
                }
                self.setf(OF, ((r ^ (r << 1)) & sign) != 0);
            }
            4 | 6 => {
                let cf = if n <= bits { (r >> (bits - n)) & 1 != 0 } else { false };
                r = if n < 32 { (r << n) & mask } else { 0 };
                self.setf(CF, cf);
                self.setf(OF, ((r & sign != 0) as u32 ^ cf as u32) != 0);
                self.szp(r, w);
            }
            5 => {
                let cf = if n <= bits { (r >> (n - 1)) & 1 != 0 } else { false };
                self.setf(OF, v & sign != 0);
                r = if n < 32 { r >> n } else { 0 };
                self.setf(CF, cf);
                self.szp(r, w);
            }
            _ => {
                let sv = if w { v as u16 as i16 as i32 } else { v as u8 as i8 as i32 };
                let n2 = n.min(bits);
                let cf = (sv >> (n2 - 1)) & 1 != 0;
                r = (sv >> n2) as u32 & mask;
                self.setf(CF, cf);
                self.setf(OF, false);
                self.szp(r, w);
            }
        }
        r
    }

    fn cond(&self, c: u8) -> bool {
        let (cf, zf, sf, of, pf) = (self.flag(CF), self.flag(ZF), self.flag(SF), self.flag(OF), self.flag(PF));
        let v = match c >> 1 {
            0 => of,
            1 => cf,
            2 => zf,
            3 => cf || zf,
            4 => sf,
            5 => pf,
            6 => sf != of,
            _ => zf || (sf != of),
        };
        if c & 1 == 1 { !v } else { v }
    }

    /// Run until CS:IP = `stop` (or `budget` instructions: Err).
    pub fn run(&mut self, bus: &mut dyn Bus, stop: (u16, u16), budget: u64) -> Result<(), String> {
        let end = self.insns + budget;
        while (self.s[CS], self.ip) != stop {
            if self.insns >= end {
                return Err(format!("driver ran {budget} instructions without returning ({:04x}:{:04x})", self.s[CS], self.ip));
            }
            self.step(bus)?;
        }
        Ok(())
    }

    fn step(&mut self, bus: &mut dyn Bus) -> Result<(), String> {
        self.insns += 1;
        let start = (self.s[CS], self.ip);
        let mut seg: Option<usize> = None;
        let mut rep: u8 = 0;
        let mut op;
        loop {
            op = self.fetch8();
            match op {
                0x26 => seg = Some(ES),
                0x2e => seg = Some(CS),
                0x36 => seg = Some(SS),
                0x3e => seg = Some(DS),
                0xf2 | 0xf3 => rep = op,
                0xf0 => {}
                _ => break,
            }
        }
        let dseg = seg.unwrap_or(DS);
        match op {
            // ALU r/m forms and accumulator-immediate forms
            0x00..=0x3f if op & 7 < 6 => {
                let alu = op >> 3;
                let w = op & 1 == 1;
                match op & 7 {
                    0..=3 => {
                        let d = self.modrm(seg);
                        let to_reg = op & 2 != 0;
                        if w {
                            let a = if to_reg { self.r[d.reg as usize] } else { self.get16(d.rm) } as u32;
                            let b = if to_reg { self.get16(d.rm) } else { self.r[d.reg as usize] } as u32;
                            let r = self.alu(alu, a, b, true) as u16;
                            if alu != 7 {
                                if to_reg { self.r[d.reg as usize] = r } else { self.set16(d.rm, r) }
                            }
                        } else {
                            let a = if to_reg { self.r8(d.reg) } else { self.get8(d.rm) } as u32;
                            let b = if to_reg { self.get8(d.rm) } else { self.r8(d.reg) } as u32;
                            let r = self.alu(alu, a, b, false) as u8;
                            if alu != 7 {
                                if to_reg { self.w8(d.reg, r) } else { self.set8(d.rm, r) }
                            }
                        }
                    }
                    4 => {
                        let b = self.fetch8() as u32;
                        let r = self.alu(alu, self.r8(0) as u32, b, false);
                        if alu != 7 {
                            self.w8(0, r as u8);
                        }
                    }
                    _ => {
                        let b = self.fetch16() as u32;
                        let r = self.alu(alu, self.r[AX] as u32, b, true);
                        if alu != 7 {
                            self.r[AX] = r as u16;
                        }
                    }
                }
            }
            0x06 | 0x0e | 0x16 | 0x1e => self.push(self.s[(op >> 3) as usize]),
            0x07 | 0x17 | 0x1f => {
                let v = self.pop();
                self.s[(op >> 3) as usize] = v;
            }
            0x40..=0x47 => self.r[(op & 7) as usize] = self.incdec(self.r[(op & 7) as usize] as u32, false, true) as u16,
            0x48..=0x4f => self.r[(op & 7) as usize] = self.incdec(self.r[(op & 7) as usize] as u32, true, true) as u16,
            0x50..=0x57 => {
                let v = if op == 0x54 { self.r[SP] } else { self.r[(op & 7) as usize] };
                self.push(v);
            }
            0x58..=0x5f => {
                let v = self.pop();
                self.r[(op & 7) as usize] = v;
            }
            0x60 => {
                let sp = self.r[SP];
                for i in 0..8 {
                    self.push(if i == SP { sp } else { self.r[i] });
                }
            }
            0x61 => {
                for i in (0..8).rev() {
                    let v = self.pop();
                    if i != SP {
                        self.r[i] = v;
                    }
                }
            }
            0x68 => {
                let v = self.fetch16();
                self.push(v);
            }
            0x6a => {
                let v = self.fetch8() as i8 as i16 as u16;
                self.push(v);
            }
            0x69 | 0x6b => {
                let d = self.modrm(seg);
                let a = self.get16(d.rm) as i16 as i32;
                let b = if op == 0x69 { self.fetch16() as i16 as i32 } else { self.fetch8() as i8 as i32 };
                let r = a * b;
                self.r[d.reg as usize] = r as u16;
                let ovf = r != (r as i16) as i32;
                self.setf(CF, ovf);
                self.setf(OF, ovf);
            }
            0x70..=0x7f => {
                let d = self.fetch8() as i8 as i16 as u16;
                if self.cond(op & 0x0f) {
                    self.ip = self.ip.wrapping_add(d);
                }
            }
            0x80..=0x83 => {
                let d = self.modrm(seg);
                let w = op & 1 == 1;
                if w {
                    let b = if op == 0x81 { self.fetch16() } else { self.fetch8() as i8 as i16 as u16 } as u32;
                    let r = self.alu(d.reg, self.get16(d.rm) as u32, b, true);
                    if d.reg != 7 {
                        self.set16(d.rm, r as u16);
                    }
                } else {
                    let b = self.fetch8() as u32;
                    let r = self.alu(d.reg, self.get8(d.rm) as u32, b, false);
                    if d.reg != 7 {
                        self.set8(d.rm, r as u8);
                    }
                }
            }
            0x84 => {
                let d = self.modrm(seg);
                self.alu(4, self.get8(d.rm) as u32, self.r8(d.reg) as u32, false);
            }
            0x85 => {
                let d = self.modrm(seg);
                self.alu(4, self.get16(d.rm) as u32, self.r[d.reg as usize] as u32, true);
            }
            0x86 => {
                let d = self.modrm(seg);
                let a = self.get8(d.rm);
                let b = self.r8(d.reg);
                self.set8(d.rm, b);
                self.w8(d.reg, a);
            }
            0x87 => {
                let d = self.modrm(seg);
                let a = self.get16(d.rm);
                let b = self.r[d.reg as usize];
                self.set16(d.rm, b);
                self.r[d.reg as usize] = a;
            }
            0x88 => {
                let d = self.modrm(seg);
                self.set8(d.rm, self.r8(d.reg));
            }
            0x89 => {
                let d = self.modrm(seg);
                self.set16(d.rm, self.r[d.reg as usize]);
            }
            0x8a => {
                let d = self.modrm(seg);
                let v = self.get8(d.rm);
                self.w8(d.reg, v);
            }
            0x8b => {
                let d = self.modrm(seg);
                self.r[d.reg as usize] = self.get16(d.rm);
            }
            0x8c => {
                let d = self.modrm(seg);
                self.set16(d.rm, self.s[(d.reg & 3) as usize]);
            }
            0x8d => {
                let d = self.modrm(seg);
                self.r[d.reg as usize] = d.ea;
            }
            0x8e => {
                let d = self.modrm(seg);
                self.s[(d.reg & 3) as usize] = self.get16(d.rm);
            }
            0x8f => {
                let d = self.modrm(seg);
                let v = self.pop();
                self.set16(d.rm, v);
            }
            0x90 => {}
            0x91..=0x97 => self.r.swap(AX, (op & 7) as usize),
            0x98 => self.r[AX] = self.r8(0) as i8 as i16 as u16,
            0x99 => self.r[DX] = if self.r[AX] & 0x8000 != 0 { 0xffff } else { 0 },
            0x9a => {
                let off = self.fetch16();
                let sg = self.fetch16();
                self.push(self.s[CS]);
                self.push(self.ip);
                self.s[CS] = sg;
                self.ip = off;
            }
            0x9c => self.push(self.flags),
            0x9d => {
                let v = self.pop();
                self.flags = (v & 0x0fd5) | 0x0002;
            }
            0x9e => self.flags = (self.flags & 0xff00) | (self.r8(4) as u16 & 0xd5) | 2,
            0x9f => self.w8(4, self.flags as u8),
            0xa0 => {
                let o = self.fetch16();
                let v = self.rb(Self::lin(self.s[dseg], o));
                self.w8(0, v);
            }
            0xa1 => {
                let o = self.fetch16();
                self.r[AX] = self.rw(Self::lin(self.s[dseg], o));
            }
            0xa2 => {
                let o = self.fetch16();
                self.wb(Self::lin(self.s[dseg], o), self.r8(0));
            }
            0xa3 => {
                let o = self.fetch16();
                self.ww(Self::lin(self.s[dseg], o), self.r[AX]);
            }
            0xa4..=0xa7 | 0xaa..=0xaf => self.string(op, dseg, rep),
            0xa8 => {
                let b = self.fetch8() as u32;
                self.alu(4, self.r8(0) as u32, b, false);
            }
            0xa9 => {
                let b = self.fetch16() as u32;
                self.alu(4, self.r[AX] as u32, b, true);
            }
            0xb0..=0xb7 => {
                let v = self.fetch8();
                self.w8(op & 7, v);
            }
            0xb8..=0xbf => self.r[(op & 7) as usize] = self.fetch16(),
            0xc0 | 0xc1 | 0xd0..=0xd3 => {
                let d = self.modrm(seg);
                let w = op & 1 == 1;
                let n = match op {
                    0xc0 | 0xc1 => self.fetch8(),
                    0xd0 | 0xd1 => 1,
                    _ => self.r8(1),
                };
                if w {
                    let r = self.shift(d.reg, self.get16(d.rm) as u32, n, true);
                    self.set16(d.rm, r as u16);
                } else {
                    let r = self.shift(d.reg, self.get8(d.rm) as u32, n, false);
                    self.set8(d.rm, r as u8);
                }
            }
            0xc2 => {
                let n = self.fetch16();
                self.ip = self.pop();
                self.r[SP] = self.r[SP].wrapping_add(n);
            }
            0xc3 => self.ip = self.pop(),
            0xc4 | 0xc5 => {
                let d = self.modrm(seg);
                let Rm::Mem(a) = d.rm else { return Err("LES/LDS with a register".into()) };
                self.r[d.reg as usize] = self.rw(a);
                self.s[if op == 0xc4 { ES } else { DS }] = self.rw(a + 2);
            }
            0xc6 => {
                let d = self.modrm(seg);
                let v = self.fetch8();
                self.set8(d.rm, v);
            }
            0xc7 => {
                let d = self.modrm(seg);
                let v = self.fetch16();
                self.set16(d.rm, v);
            }
            0xc8 => {
                let size = self.fetch16();
                let level = self.fetch8() & 0x1f;
                self.push(self.r[BP]);
                let frame = self.r[SP];
                for i in 1..level {
                    let a = Self::lin(self.s[SS], self.r[BP].wrapping_sub(2 * i as u16));
                    let v = self.rw(a);
                    self.push(v);
                }
                if level > 0 {
                    self.push(frame);
                }
                self.r[BP] = frame;
                self.r[SP] = self.r[SP].wrapping_sub(size);
            }
            0xc9 => {
                self.r[SP] = self.r[BP];
                self.r[BP] = self.pop();
            }
            0xca | 0xcb => {
                let n = if op == 0xca { self.fetch16() } else { 0 };
                self.ip = self.pop();
                self.s[CS] = self.pop();
                self.r[SP] = self.r[SP].wrapping_add(n);
            }
            0xcc | 0xcd => {
                let n = if op == 0xcc { 3 } else { self.fetch8() };
                if !bus.int(n, self) {
                    return Err(format!("int {n:02x}h (ah {:02x}h) at {:04x}:{:04x} not handled", self.r8(4), start.0, start.1));
                }
            }
            0xcf => {
                self.ip = self.pop();
                self.s[CS] = self.pop();
                self.flags = (self.pop() & 0x0fd5) | 0x0002;
            }
            0xd7 => {
                let a = Self::lin(self.s[dseg], self.r[BX].wrapping_add(self.r8(0) as u16));
                let v = self.rb(a);
                self.w8(0, v);
            }
            0xe0..=0xe2 => {
                let d = self.fetch8() as i8 as i16 as u16;
                self.r[CX] = self.r[CX].wrapping_sub(1);
                let go = self.r[CX] != 0
                    && match op {
                        0xe0 => !self.flag(ZF),
                        0xe1 => self.flag(ZF),
                        _ => true,
                    };
                if go {
                    self.ip = self.ip.wrapping_add(d);
                }
            }
            0xe3 => {
                let d = self.fetch8() as i8 as i16 as u16;
                if self.r[CX] == 0 {
                    self.ip = self.ip.wrapping_add(d);
                }
            }
            0xe4 | 0xe5 | 0xec | 0xed => {
                let port = if op < 0xe8 { self.fetch8() as u16 } else { self.r[DX] };
                self.insns += IO_INSNS;
                let now = self.now_ns();
                let lo = bus.inb(port, now);
                if op & 1 == 1 {
                    let hi = bus.inb(port.wrapping_add(1), now);
                    self.r[AX] = lo as u16 | (hi as u16) << 8;
                } else {
                    self.w8(0, lo);
                }
            }
            0xe6 | 0xe7 | 0xee | 0xef => {
                let port = if op < 0xe8 { self.fetch8() as u16 } else { self.r[DX] };
                self.insns += IO_INSNS;
                let now = self.now_ns();
                bus.outb(port, self.r8(0), now);
                if op & 1 == 1 {
                    bus.outb(port.wrapping_add(1), self.r8(4), now);
                }
            }
            0xe8 => {
                let d = self.fetch16();
                self.push(self.ip);
                self.ip = self.ip.wrapping_add(d);
            }
            0xe9 => {
                let d = self.fetch16();
                self.ip = self.ip.wrapping_add(d);
            }
            0xea => {
                let off = self.fetch16();
                let sg = self.fetch16();
                self.ip = off;
                self.s[CS] = sg;
            }
            0xeb => {
                let d = self.fetch8() as i8 as i16 as u16;
                self.ip = self.ip.wrapping_add(d);
            }
            0xf5 => self.flags ^= CF,
            0xf6 | 0xf7 => {
                let d = self.modrm(seg);
                let w = op == 0xf7;
                self.group3(d, w)?;
            }
            0xf8 => self.setf(CF, false),
            0xf9 => self.setf(CF, true),
            0xfa => self.setf(IF, false),
            0xfb => self.setf(IF, true),
            0xfc => self.setf(DF, false),
            0xfd => self.setf(DF, true),
            0xfe => {
                let d = self.modrm(seg);
                match d.reg {
                    0 | 1 => {
                        let r = self.incdec(self.get8(d.rm) as u32, d.reg == 1, false);
                        self.set8(d.rm, r as u8);
                    }
                    _ => return Err(format!("opcode FE /{} at {:04x}:{:04x}", d.reg, start.0, start.1)),
                }
            }
            0xff => {
                let d = self.modrm(seg);
                match d.reg {
                    0 | 1 => {
                        let r = self.incdec(self.get16(d.rm) as u32, d.reg == 1, true);
                        self.set16(d.rm, r as u16);
                    }
                    2 => {
                        let t = self.get16(d.rm);
                        self.push(self.ip);
                        self.ip = t;
                    }
                    3 | 5 => {
                        let Rm::Mem(a) = d.rm else { return Err("far call/jmp through a register".into()) };
                        let (off, sg) = (self.rw(a), self.rw(a + 2));
                        if d.reg == 3 {
                            self.push(self.s[CS]);
                            self.push(self.ip);
                        }
                        self.ip = off;
                        self.s[CS] = sg;
                    }
                    4 => self.ip = self.get16(d.rm),
                    6 => {
                        let v = self.get16(d.rm);
                        self.push(v);
                    }
                    _ => return Err(format!("opcode FF /7 at {:04x}:{:04x}", start.0, start.1)),
                }
            }
            _ => return Err(format!("opcode {op:02x} at {:04x}:{:04x} not implemented", start.0, start.1)),
        }
        Ok(())
    }

    fn group3(&mut self, d: Decoded, w: bool) -> Result<(), String> {
        match d.reg {
            0 | 1 => {
                if w {
                    let b = self.fetch16() as u32;
                    self.alu(4, self.get16(d.rm) as u32, b, true);
                } else {
                    let b = self.fetch8() as u32;
                    self.alu(4, self.get8(d.rm) as u32, b, false);
                }
            }
            2 => {
                if w {
                    let v = !self.get16(d.rm);
                    self.set16(d.rm, v);
                } else {
                    let v = !self.get8(d.rm);
                    self.set8(d.rm, v);
                }
            }
            3 => {
                if w {
                    let a = self.get16(d.rm) as u32;
                    let r = self.alu(5, 0, a, true);
                    self.set16(d.rm, r as u16);
                } else {
                    let a = self.get8(d.rm) as u32;
                    let r = self.alu(5, 0, a, false);
                    self.set8(d.rm, r as u8);
                }
            }
            4 => {
                if w {
                    let r = self.r[AX] as u32 * self.get16(d.rm) as u32;
                    self.r[AX] = r as u16;
                    self.r[DX] = (r >> 16) as u16;
                    self.setf(CF, r >> 16 != 0);
                    self.setf(OF, r >> 16 != 0);
                } else {
                    let r = self.r8(0) as u16 * self.get8(d.rm) as u16;
                    self.r[AX] = r;
                    self.setf(CF, r >> 8 != 0);
                    self.setf(OF, r >> 8 != 0);
                }
            }
            5 => {
                if w {
                    let r = self.r[AX] as i16 as i32 * self.get16(d.rm) as i16 as i32;
                    self.r[AX] = r as u16;
                    self.r[DX] = (r >> 16) as u16;
                    let ovf = r != (r as i16) as i32;
                    self.setf(CF, ovf);
                    self.setf(OF, ovf);
                } else {
                    let r = self.r8(0) as i8 as i16 * self.get8(d.rm) as i8 as i16;
                    self.r[AX] = r as u16;
                    let ovf = r != (r as i8) as i16;
                    self.setf(CF, ovf);
                    self.setf(OF, ovf);
                }
            }
            6 => {
                if w {
                    let dv = self.get16(d.rm) as u32;
                    let n = (self.r[DX] as u32) << 16 | self.r[AX] as u32;
                    if dv == 0 || n / dv > 0xffff {
                        return Err("divide error".into());
                    }
                    self.r[AX] = (n / dv) as u16;
                    self.r[DX] = (n % dv) as u16;
                } else {
                    let dv = self.get8(d.rm) as u16;
                    let n = self.r[AX];
                    if dv == 0 || n / dv > 0xff {
                        return Err("divide error".into());
                    }
                    self.r[AX] = (n / dv) | (n % dv) << 8;
                }
            }
            _ => {
                if w {
                    let dv = self.get16(d.rm) as i16 as i32;
                    let n = ((self.r[DX] as u32) << 16 | self.r[AX] as u32) as i32;
                    if dv == 0 || n / dv > 0x7fff || n / dv < -0x8000 {
                        return Err("divide error".into());
                    }
                    self.r[AX] = (n / dv) as u16;
                    self.r[DX] = (n % dv) as u16;
                } else {
                    let dv = self.get8(d.rm) as i8 as i16;
                    let n = self.r[AX] as i16;
                    if dv == 0 || n / dv > 0x7f || n / dv < -0x80 {
                        return Err("divide error".into());
                    }
                    self.r[AX] = ((n / dv) as u8) as u16 | (((n % dv) as u8) as u16) << 8;
                }
            }
        }
        let _ = d.md;
        let _ = d.seg_lin;
        Ok(())
    }

    fn string(&mut self, op: u8, dseg: usize, rep: u8) {
        let w = op & 1 == 1;
        let step: u16 = if w { 2 } else { 1 };
        let delta = if self.flag(DF) { step.wrapping_neg() } else { step };
        loop {
            if rep != 0 && self.r[CX] == 0 {
                break;
            }
            let src = Self::lin(self.s[dseg], self.r[SI]);
            let dst = Self::lin(self.s[ES], self.r[DI]);
            let mut cmp_eq = None;
            match op {
                0xa4 => {
                    let v = self.rb(src);
                    self.wb(dst, v);
                }
                0xa5 => {
                    let v = self.rw(src);
                    self.ww(dst, v);
                }
                0xa6 | 0xa7 => {
                    let (a, b) = if w { (self.rw(src) as u32, self.rw(dst) as u32) } else { (self.rb(src) as u32, self.rb(dst) as u32) };
                    self.alu(7, a, b, w);
                    cmp_eq = Some(self.flag(ZF));
                }
                0xaa => self.wb(dst, self.r8(0)),
                0xab => self.ww(dst, self.r[AX]),
                0xac => {
                    let v = self.rb(src);
                    self.w8(0, v);
                }
                0xad => self.r[AX] = self.rw(src),
                _ => {
                    let (a, b) = if w { (self.r[AX] as u32, self.rw(dst) as u32) } else { (self.r8(0) as u32, self.rb(dst) as u32) };
                    self.alu(7, a, b, w);
                    cmp_eq = Some(self.flag(ZF));
                }
            }
            match op {
                0xa4..=0xa7 => {
                    self.r[SI] = self.r[SI].wrapping_add(delta);
                    self.r[DI] = self.r[DI].wrapping_add(delta);
                }
                0xaa | 0xab | 0xae | 0xaf => self.r[DI] = self.r[DI].wrapping_add(delta),
                _ => self.r[SI] = self.r[SI].wrapping_add(delta),
            }
            if rep == 0 {
                break;
            }
            self.r[CX] = self.r[CX].wrapping_sub(1);
            self.insns += 1;
            if let Some(eq) = cmp_eq {
                if (rep == 0xf3 && !eq) || (rep == 0xf2 && eq) {
                    break;
                }
            }
        }
    }
}
