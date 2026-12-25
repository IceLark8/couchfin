#!/usr/bin/env python3
"""licenses.py LIBMPV_WORKDIR OUT: collect the licence texts that go into the packages.

Reads the Rust crates in use from cargo, the video library's parts from the
folder build-libmpv.sh worked in, and system libraries from /usr/share/doc.
"""
import json, pathlib, re, shutil, subprocess, sys

work, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
root = pathlib.Path(__file__).resolve().parent.parent
shutil.rmtree(out, ignore_errors=True)
out.mkdir(parents=True)

shutil.copy(root / "assets/Inter-LICENSE.txt", out / "font-Inter.txt")

# The parts of libmpv, each with whatever licence files it ships.
wanted = re.compile(r"^(COPYING|LICEN[CS]E|Copyright|README)[-.\w]*$", re.I)
for d in sorted(work.glob("*-*")):
    if not d.is_dir() or d.name.startswith("b-"):
        continue
    files = [f for f in sorted(d.iterdir()) if f.is_file() and wanted.match(f.name)]
    named = [f for f in files if not f.name.upper().startswith("README")] or files
    text = "".join(f"==== {f.name} ====\n{f.read_text(errors='replace')}\n" for f in named)
    if d.name.startswith("nv-"):
        # Its licence is only in the headers themselves.
        text += (d / "include/ffnvcodec/nvEncodeAPI.h").read_text(errors="replace").split("*/")[0] + "*/\n"
    (out / f"video-{d.name}.txt").write_text(text)

# System libraries copied into the Linux package.
for name in ["libfribidi0", "libunibreak5", "libssl3t64", "libdisplay-info1", "libxss1", "libxpresent1"]:
    f = pathlib.Path("/usr/share/doc") / name / "copyright"
    shutil.copy(f, out / f"linux-{name}.txt")

# Rust crates: same text only once.
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root))
used = {n["id"] for n in meta["resolve"]["nodes"]}
texts, listing = {}, []
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if p["id"] not in used or p["name"] == "couchfin":
        continue
    listing.append(f"{p['name']} {p['version']}  {p.get('license') or 'see its files'}  {p.get('repository') or ''}")
    for f in sorted(pathlib.Path(p["manifest_path"]).parent.glob("*")):
        if f.is_file() and re.match(r"(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT)", f.name, re.I):
            texts.setdefault(f.read_text(errors="replace").strip(), []).append(p["name"])
with open(out / "rust-crates.txt", "w") as f:
    f.write("Couchfin is built with these Rust packages:\n\n" + "\n".join(listing) + "\n")
    for t, names in texts.items():
        f.write(f"\n\n==== {', '.join(sorted(set(names)))} ====\n{t}\n")

(out / "SOURCES.txt").write_text("""Where the source code of everything in this package is
======================================================

Couchfin            https://github.com/IceLark8/couchfin (the tag of this version)
Rust crates         https://crates.io, names and versions in rust-crates.txt
Font Inter          https://github.com/rsms/inter

Linux, folder lib: libmpv.so.2 is built unchanged by packaging/build-libmpv.sh in
the Couchfin source code from
""" + "".join(f"  {n}\n" for n in sorted(d.name for d in work.glob("*-*") if d.is_dir() and not d.name.startswith("b-"))) + """
  https://github.com/mpv-player/mpv           https://github.com/FFmpeg/FFmpeg
  https://github.com/haasn/libplacebo         https://github.com/libass/libass
  https://github.com/videolan/dav1d           https://github.com/FFmpeg/nv-codec-headers
The other libraries there are unchanged copies from Ubuntu 24.04. Their source is
at https://packages.ubuntu.com under source packages fribidi, libunibreak, openssl,
libdisplay-info, libxss and libxpresent.

Windows: libmpv-2.dll is the unchanged build mpv-dev-x86_64-20261108-git-55d3feb45c
from https://sourceforge.net/projects/mpv-player-windows/files/libmpv/, made with
https://github.com/shinchiro/mpv-winbuild-cmake from mpv commit 55d3feb45c and FFmpeg
commit 1ddef7d76. That project lists every library inside it, all under licences
that fit the GPL, version 3.

If you can't get the source of a part under the GPL or LGPL from these places, ask at
https://github.com/IceLark8/couchfin/issues and it will be provided.
""")
