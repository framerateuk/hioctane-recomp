#!/usr/bin/env python3
"""Survey a DOS/4GW LE exe: interrupts (with AX guessed from the instructions before), port I/O, far calls,
references to video memory, and the code that references each AIL_* debug string.

    python3 survey.py GAME.EXE
"""
import collections
import os
import re
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "screamer2"))
from le_load import load  # noqa: E402

import capstone  # noqa: E402
from capstone import x86  # noqa: E402

img = load(sys.argv[1])
mem = bytes(img.mem)
code = [(o["base"], o["base"] + o["vsize"]) for o in img.objects if o["flags"] & 4]


def incode(a):
    return any(lo <= a < hi for lo, hi in code)


md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
md.detail = True
insns = {}
work = [img.eip] + [t for t in img.fixups.values() if incode(t)]
while work:
    a = work.pop()
    while incode(a) and a not in insns:
        ins = next(md.disasm(mem[a:a + 16], a, 1), None)
        if ins is None:
            break
        insns[a] = ins
        g = ins.groups
        if x86.X86_GRP_JUMP in g or x86.X86_GRP_CALL in g:
            op = ins.operands[0] if ins.operands else None
            if op is not None and op.type == x86.X86_OP_IMM:
                work.append(op.imm)
            if ins.mnemonic == "jmp":
                break
        if x86.X86_GRP_RET in g or ins.mnemonic in ("hlt", "iret", "iretd") or ins.mnemonic.startswith("ljmp"):
            break
        a += ins.size

order = sorted(insns)
idx = {a: i for i, a in enumerate(order)}
print(f"instructions reached: {len(order)}")


def guess_ax(a):
    """Look back up to 8 instructions for mov ax/ah/eax, imm."""
    i = idx[a]
    ah = ax = None
    for j in range(i - 1, max(-1, i - 9), -1):
        p = insns[order[j]]
        m = re.match(r"mov (eax|ax|ah|al), (0x[0-9a-f]+|\d+)$", f"{p.mnemonic} {p.op_str}")
        if m:
            r, v = m.group(1), int(m.group(2), 0)
            if r in ("eax", "ax"):
                return f"ax={v & 0xffff:04x}"
            if r == "ah" and ah is None:
                ah = v
                return f"ah={v:02x}"
    return "ax=?"


ints = collections.Counter()
ports = collections.Counter()
farc = []
vram = []
for a in order:
    ins = insns[a]
    t = f"{ins.mnemonic} {ins.op_str}"
    if ins.mnemonic == "int":
        ints[(ins.op_str, guess_ax(a))] += 1
    elif ins.mnemonic in ("in", "out", "insb", "insw", "insd", "outsb", "outsw", "outsd", "rep outsb", "rep insb"):
        port = re.search(r"(0x[0-9a-f]+|dx)", ins.op_str)
        pv = port.group(1) if port else "?"
        if pv == "dx":
            # look back for mov dx, imm
            i = idx[a]
            for j in range(i - 1, max(-1, i - 6), -1):
                m = re.match(r"mov (e?dx), (0x[0-9a-f]+)$", f"{insns[order[j]].mnemonic} {insns[order[j]].op_str}")
                if m:
                    pv = f"dx={m.group(2)}"
                    break
        ports[(ins.mnemonic, pv)] += 1
    if ins.mnemonic.startswith("lcall") or ins.mnemonic.startswith("ljmp"):
        farc.append((a, t))
    for v in re.findall(r"0x[0-9a-f]+", ins.op_str):
        if 0xa0000 <= int(v, 16) < 0xc0000 and "0xa0000" in ins.op_str or v in ("0xa000",):
            vram.append((a, t))

print("\n== interrupts (int, guessed ax) : count")
for (n, ax), c in sorted(ints.items()):
    print(f"  int {n:5} {ax:9} {c}")
print("\n== port I/O")
for (mn, p), c in sorted(ports.items()):
    print(f"  {mn:6} {p:12} {c}")
print("\n== far calls / jumps")
for a, t in farc[:20]:
    print(f"  {a:x} {t}")
print(f"\n== video memory references ({len(vram)})")
for a, t in vram[:20]:
    print(f"  {a:x} {t}")

# AIL strings -> referencing code
print("\n== AIL debug strings -> referencing instruction")
for m in re.finditer(rb"AIL_[A-Za-z0-9_]+\(", mem):
    s = m.group(0)[:-1].decode()
    # the format string may start a few bytes earlier (length / tab characters): find its start (after a 0 byte)
    st = mem.rfind(b"\0", 0, m.start()) + 1
    refs = [a for a in order if f"{st:#x}" in insns[a].op_str or f"{m.start():#x}" in insns[a].op_str]
    print(f"  {s:42} str {st:x} refs {' '.join(f'{r:x}' for r in refs[:4])}")
