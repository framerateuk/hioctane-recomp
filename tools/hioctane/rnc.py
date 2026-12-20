#!/usr/bin/env python3
"""RNC (ProPack) method 1 decompressor: a Python port of mgcarpet's crates/mgc-import/src/rnc.rs (GPL-3).

    python3 rnc.py IN.DAT OUT.BIN        # unpack one file (CRCs checked)
    from rnc import unpack                # unpack(bytes) -> bytes
"""
import struct
import sys

_T = []
for n in range(256):
    c = n
    for _ in range(8):
        c = (c >> 1) ^ 0xA001 if c & 1 else c >> 1
    _T.append(c)


def crc16(d):
    c = 0
    for b in d:
        c ^= b
        c = (c >> 8) ^ _T[c & 0xFF]
    return c


def _inv(v, n):
    o = 0
    for _ in range(n):
        o = (o << 1) | (v & 1)
        v >>= 1
    return o


class _M1:
    def __init__(self, src):
        self.s, self.p, self.buf, self.cnt = src, 0, 0, 0

    def byte(self):
        if self.p >= len(self.s) + 8:
            raise EOFError
        b = self.s[self.p] if self.p < len(self.s) else 0
        self.p += 1
        return b

    def peek(self, i):
        j = self.p + i
        return self.s[j] if j < len(self.s) else 0

    def bits(self, n):
        v, cur = 0, 1
        for _ in range(n):
            if self.cnt == 0:
                b1, b2 = self.byte(), self.byte()
                self.buf = (self.peek(1) << 24) | (self.peek(0) << 16) | (b2 << 8) | b1
                self.cnt = 16
            if self.buf & 1:
                v |= cur
            self.buf >>= 1
            cur <<= 1
            self.cnt -= 1
        return v

    def reprime(self):
        ahead = (self.peek(2) << 16) | (self.peek(1) << 8) | self.peek(0)
        kept = self.buf & ((1 << self.cnt) - 1)
        self.buf = ((ahead << self.cnt) & 0xFFFFFFFF) | kept

    def table(self):
        depth, code = [0] * 16, [0] * 16
        n = self.bits(5)
        if n == 0:
            return depth, code
        n = min(n, 16)
        for i in range(n):
            depth[i] = self.bits(4)
        val, div = 0, 0x80000000
        for bc in range(1, 17):
            for i in range(n):
                if depth[i] == bc:
                    code[i] = _inv(val // div, bc)
                    val = (val + div) & 0xFFFFFFFF
            div >>= 1
        return depth, code

    def decode(self, t):
        depth, code = t
        for i in range(16):
            d = depth[i]
            if d and code[i] == self.buf & ((1 << d) - 1):
                self.bits(d)
                if i < 2:
                    return i
                return self.bits(i - 1) | (1 << (i - 1))
        raise ValueError("bad Huffman code")


def unpack(data):
    assert data[:3] == b"RNC", "not RNC"
    method = data[3] & 3
    usize, psize, ucrc, pcrc = struct.unpack_from(">IIHH", data, 4)
    payload = data[18:18 + psize]
    assert crc16(payload) == pcrc, "packed CRC"
    assert method == 1, f"method {method}"
    s, out = _M1(payload), bytearray()
    assert s.bits(1) == 0 and s.bits(1) == 0
    done = 0
    while done < usize:
        raw, ln, pos = s.table(), s.table(), s.table()
        sub = s.bits(16)
        while sub:
            sub -= 1
            n = s.decode(raw)
            done += n
            if n:
                for _ in range(n):
                    out.append(s.byte())
                s.reprime()
            if sub:
                off = s.decode(ln) + 1
                cnt = s.decode(pos) + 2
                done += cnt
                for _ in range(cnt):
                    out.append(out[-off])
    assert crc16(out) == ucrc, "unpacked CRC"
    return bytes(out)


if __name__ == "__main__":
    d = open(sys.argv[1], "rb").read()
    open(sys.argv[2], "wb").write(unpack(d) if d[:3] == b"RNC" else d)
