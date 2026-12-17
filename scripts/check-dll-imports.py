#!/usr/bin/env python3
"""Check that a Windows native file (the Python package's `_lorefile.pyd`) loads no C or C++ runtime a
computer may lack (#54, as scripts/check-links.sh does for macOS and Linux): the Visual C++ runtime
(MSVCP140.dll, VCRUNTIME140*.dll, …) is compiled in with crt-static, so a Windows without the
redistributable still imports it. It reads the file's import table (PE32+) with no tool to install.

    python scripts/check-dll-imports.py lorefile/_lorefile.pyd
"""
import re
import struct
import sys

# runtimes a computer may not have: compiled in, never linked
NOT_ALLOWED = re.compile(r"^(msvcp|vcruntime|concrt|vccorlib|vcomp|libssl|libcrypto|libgit2)", re.I)


def imports(path):
    data = open(path, "rb").read()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        sys.exit(f"{path}: not a PE file")
    sections, opt_size = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    dirs = opt + (112 if magic == 0x20B else 96)
    table = opt + opt_size

    def offset(rva):
        for i in range(sections):
            s = table + 40 * i
            vsize, vaddr, rsize, raw = struct.unpack_from("<IIII", data, s + 8)
            if vaddr <= rva < vaddr + max(vsize, rsize):
                return rva - vaddr + raw
        raise ValueError(f"RVA {rva:#x} is in no section")

    def name_at(rva):
        o = offset(rva)
        return data[o:data.index(b"\0", o)].decode("ascii", "replace")

    names = []
    # the import table (directory 1, 20-byte descriptors) and the delay-load one (directory 13, 32-byte)
    for index, size, name_field in ((1, 20, 12), (13, 32, 4)):
        rva = struct.unpack_from("<I", data, dirs + 8 * index)[0]
        if not rva:
            continue
        o = offset(rva)
        while True:
            entry = data[o:o + size]
            if entry == b"\0" * size:
                break
            names.append(name_at(struct.unpack_from("<I", entry, name_field)[0]))
            o += size
    return names


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    bad = False
    for path in sys.argv[1:]:
        names = imports(path)
        print(f"{path} imports: {', '.join(names)}")
        for n in names:
            if NOT_ALLOWED.match(n):
                print(f"::error::{path} loads {n}, which a Windows computer without it can't load: compile it in (crt-static)")
                bad = True
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
