#!/usr/bin/env python3
"""Callers of each AIL_* API wrapper in a DOS/4GW LE exe: python3 ailcallers.py GAME.EXE"""
import bisect, collections, os, re, struct, sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "screamer2"))
from le_load import load
img = load(sys.argv[1]); mem = bytes(img.mem)
code = [(o["base"], o["base"] + o["vsize"]) for o in img.objects if o["flags"] & 4]
calls = collections.defaultdict(list)
for lo, hi in code:
    for a in range(lo, hi - 5):
        if mem[a] == 0xE8:
            t = (a + 5 + struct.unpack('<i', mem[a + 1:a + 5])[0]) & 0xffffffff
            if lo <= t < hi: calls[t].append(a)
targets = sorted(calls)
import capstone
md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
PAD = {'lea', 'mov', 'nop', 'xchg'}
def padded_end(a):
    # does a 16-aligned address follow a ret and only no-op padding?
    for k in range(1, 17):
        if mem[a - k] == 0xc3 or (mem[a - k] == 0xc2 and k >= 3):
            ok = True; p = a - k + (1 if mem[a - k] == 0xc3 else 3)
            if p > a: continue
            for ins in md.disasm(mem[p:a], p):
                ops = ins.op_str.replace(' ', '')
                if ins.mnemonic not in PAD or (ins.mnemonic in ('lea','mov') and not re.match(r'^(\w+),(\w+|\[\1(\+0)?\]|dwordptr\[\1(\+0)?\])$', ops) ):
                    ok = False; break
                p = ins.address + ins.size
            if ok and p == a: return True
    return False
def start_of(r):
    a = r & ~15
    while a > r - 0x400:
        if padded_end(a): return a
        a -= 16
    return None
# string -> referencing instruction (push imm32 / mov reg, imm32 of the string address)
seen = set()
for m in re.finditer(rb'AIL_[A-Za-z_0-9]+', mem):
    s = m.start(); name = m.group(0).decode()
    while s > 0 and mem[s - 1] != 0: s -= 1
    if s in seen: continue
    seen.add(s)
    needle = struct.pack('<I', s)
    refs = [i for lo, hi in code for i in range(lo, hi) if mem[i:i + 4] == needle]
    if not refs: continue
    r = refs[0]; fn = start_of(r)
    print(f"{name:34} fn {fn:#x} callers {' '.join(hex(c) for c in calls.get(fn, []))}")
