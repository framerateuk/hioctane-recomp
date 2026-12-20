#!/usr/bin/env python3
"""Recursive disassembly of a DOS/4GW LE exe (sys.argv[1]), from the entry point and every code address a fixup
names, following calls and jumps. Imported by ctx.py: `from walk import insns, order, idx`
(insns: {address: capstone instruction}, order: sorted addresses, idx: address -> position in order).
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
