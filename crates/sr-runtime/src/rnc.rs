//! RNC ProPack method 1, the packer of Bullfrog's data files (Hi-Octane's `.DAT` files, the intro's sound bank).
//! Ported from `tools/hioctane/rnc.py`, itself a port of mgcarpet's `crates/mgc-import/src/rnc.rs` (GPL-3).

fn crc16(d: &[u8]) -> u16 {
    static TABLE: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u16; 256];
        for (n, e) in t.iter_mut().enumerate() {
            let mut c = n as u16;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0xa001 } else { c >> 1 };
            }
            *e = c;
        }
        t
    });
    d.iter().fold(0u16, |c, &b| {
        let c = c ^ b as u16;
        (c >> 8) ^ t[(c & 0xff) as usize]
    })
}

/// A Huffman table: code length and (bit-reversed) code of each of up to 16 symbols.
struct Table {
    depth: [u32; 16],
    code: [u32; 16],
}

struct Bits<'a> {
    s: &'a [u8],
    p: usize,
    buf: u32,
    cnt: u32,
}

impl Bits<'_> {
    fn at(&self, i: usize) -> u32 {
        self.s.get(i).copied().unwrap_or(0) as u32
    }

    fn byte(&mut self) -> Result<u8, String> {
        if self.p >= self.s.len() + 8 {
            return Err("RNC: packed data ends early".into());
        }
        let b = self.at(self.p) as u8;
        self.p += 1;
        Ok(b)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let (mut v, mut cur) = (0u32, 1u32);
        for _ in 0..n {
            if self.cnt == 0 {
                let (b1, b2) = (self.byte()? as u32, self.byte()? as u32);
                self.buf = (self.at(self.p + 1) << 24) | (self.at(self.p) << 16) | (b2 << 8) | b1;
                self.cnt = 16;
            }
            if self.buf & 1 != 0 {
                v |= cur;
            }
            self.buf >>= 1;
            cur <<= 1;
            self.cnt -= 1;
        }
        Ok(v)
    }

    /// After literal bytes: the bit buffer's upper part refilled from the new position.
    fn reprime(&mut self) {
        let ahead = (self.at(self.p + 2) << 16) | (self.at(self.p + 1) << 8) | self.at(self.p);
        let kept = if self.cnt >= 32 { self.buf } else { self.buf & ((1u32 << self.cnt) - 1) };
        self.buf = (((ahead as u64) << self.cnt) as u32) | kept;
    }

    fn table(&mut self) -> Result<Table, String> {
        let mut t = Table { depth: [0; 16], code: [0; 16] };
        let n = self.bits(5)?.min(16) as usize;
        if n == 0 {
            return Ok(t);
        }
        for i in 0..n {
            t.depth[i] = self.bits(4)?;
        }
        let (mut val, mut div) = (0u32, 0x8000_0000u32);
        for bc in 1..=16 {
            for i in 0..n {
                if t.depth[i] == bc {
                    let v = val / div;
                    t.code[i] = v.reverse_bits() >> (32 - bc);
                    val = val.wrapping_add(div);
                }
            }
            div >>= 1;
        }
        Ok(t)
    }

    fn decode(&mut self, t: &Table) -> Result<u32, String> {
        for i in 0..16 {
            let d = t.depth[i];
            if d != 0 && t.code[i] == self.buf & ((1u32 << d) - 1) {
                self.bits(d)?;
                if i < 2 {
                    return Ok(i as u32);
                }
                return Ok(self.bits(i as u32 - 1)? | (1 << (i - 1)));
            }
        }
        Err("RNC: bad Huffman code".into())
    }
}

/// Is this an RNC-packed block?
pub fn is_packed(d: &[u8]) -> bool {
    d.len() >= 18 && &d[0..3] == b"RNC"
}

/// The packed block's whole length (header and data).
pub fn packed_len(d: &[u8]) -> Option<usize> {
    is_packed(d).then(|| 18 + u32::from_be_bytes(d[8..12].try_into().unwrap()) as usize)
}

/// Unpack an RNC method 1 block (both CRCs checked).
pub fn unpack(d: &[u8]) -> Result<Vec<u8>, String> {
    if !is_packed(d) {
        return Err("RNC: no header".into());
    }
    if d[3] & 3 != 1 {
        return Err(format!("RNC: method {} not supported", d[3] & 3));
    }
    let usize_ = u32::from_be_bytes(d[4..8].try_into().unwrap()) as usize;
    let psize = u32::from_be_bytes(d[8..12].try_into().unwrap()) as usize;
    let ucrc = u16::from_be_bytes([d[12], d[13]]);
    let pcrc = u16::from_be_bytes([d[14], d[15]]);
    let payload = d.get(18..18 + psize).ok_or("RNC: packed data cut short")?;
    if crc16(payload) != pcrc {
        return Err("RNC: packed data CRC".into());
    }
    let mut s = Bits { s: payload, p: 0, buf: 0, cnt: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(usize_);
    s.bits(2)?;
    while out.len() < usize_ {
        let (raw, len, pos) = (s.table()?, s.table()?, s.table()?);
        let mut sub = s.bits(16)?;
        while sub > 0 {
            sub -= 1;
            let n = s.decode(&raw)?;
            for _ in 0..n {
                out.push(s.byte()?);
            }
            if n > 0 {
                s.reprime();
            }
            if sub > 0 {
                let off = s.decode(&len)? as usize + 1;
                let cnt = s.decode(&pos)? as usize + 2;
                if off > out.len() {
                    return Err("RNC: copy from before the start".into());
                }
                for _ in 0..cnt {
                    out.push(out[out.len() - off]);
                }
            }
        }
    }
    if crc16(&out) != ucrc {
        return Err("RNC: unpacked data CRC".into());
    }
    Ok(out)
}
