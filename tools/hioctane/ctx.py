#!/usr/bin/env python3
"""ctx.py EXE REGEX [BEFORE] [AFTER]: every instruction the recursive disassembly (walk.py) reaches whose text
matches REGEX, with BEFORE / AFTER instructions of context."""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from walk import insns, order  # noqa: E402  (walk.py disassembles sys.argv[1] on import)

pat = re.compile(sys.argv[2])
before = int(sys.argv[3]) if len(sys.argv) > 3 else 6
after = int(sys.argv[4]) if len(sys.argv) > 4 else 1
for i, a in enumerate(order):
    x = insns[a]
    if pat.search(f"{x.mnemonic} {x.op_str}"):
        print("----")
        for b in order[max(0, i - before): i + after + 1]:
            y = insns[b]
            print(f"{b:6x}  {y.mnemonic} {y.op_str}")
