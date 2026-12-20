#!/usr/bin/env python3
"""dis.py EXE ADDR [COUNT] [BACK]: disassemble COUNT instructions from ADDR (hex), starting BACK bytes earlier."""
import os
import sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "screamer2"))
from le_load import load
import capstone
img = load(sys.argv[1]); mem = bytes(img.mem)
a = int(sys.argv[2], 16); n = int(sys.argv[3]) if len(sys.argv) > 3 else 30
a -= int(sys.argv[4], 16) if len(sys.argv) > 4 else 0
md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
for i, ins in enumerate(md.disasm(mem[a:a + 16 * n], a)):
    if i >= n: break
    print(f"{ins.address:6x}  {ins.bytes.hex():22} {ins.mnemonic} {ins.op_str}")
