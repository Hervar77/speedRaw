#!/usr/bin/env python3
"""Checks that programs run on Ubuntu 24.04 and everything newer: they must not need functions that
came later. Needs objdump. Usage: check.py FILE..."""

import re
import subprocess
import sys

OLDEST = {"GLIBC": (2, 39), "GLIBCXX": (3, 4, 33), "CXXABI": (1, 3, 15), "GCC": (14, 0, 0)}

failed = False
for file in sys.argv[1:]:
    table = subprocess.run(["objdump", "-T", file], capture_output=True, text=True, check=True).stdout
    for line in table.splitlines():
        found = re.search(r"\*UND\*.*?\(?(GLIBCXX|GLIBC|CXXABI|GCC)_([0-9.]+)\)?\s+(\S+)$", line)
        if found and tuple(map(int, found[2].split("."))) > OLDEST[found[1]]:
            print(f"{file}: {found[3]} needs {found[1]} {found[2]}", file=sys.stderr)
            failed = True
sys.exit(failed)
