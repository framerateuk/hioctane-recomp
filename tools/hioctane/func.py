#!/usr/bin/env python3
"""func.py EXE ADDR...: the function (nearest call target at or below) holding each address, and its callers."""
import bisect
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
addrs = [int(a, 16) for a in sys.argv[2:]]
sys.argv = sys.argv[:2]
from walk import insns, order  # noqa: E402

targets = {}
for a in order:
    x = insns[a]
    if x.mnemonic == "call" and x.op_str.startswith("0x"):
        targets.setdefault(int(x.op_str, 16), []).append(a)
starts = sorted(targets)
for a in addrs:
    i = bisect.bisect_right(starts, a) - 1
    f = starts[i] if i >= 0 else None
    callers = targets.get(f, [])
    def fn(c):
        j = bisect.bisect_right(starts, c) - 1
        return starts[j] if j >= 0 else 0
    print(f"{a:x}: in {f:x}; called from " + ", ".join(f"{c:x} (in {fn(c):x})" for c in callers[:12]))
