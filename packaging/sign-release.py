#!/usr/bin/env python3
"""sign-release.py KEY.pem NOTES.txt DIR: write update.json and its signature.

DIR holds couchfin-VERSION-linux-x86_64.tar.gz and
couchfin-VERSION-windows-x86_64.tar.gz. The app only accepts updates signed
with the key whose public half is in src/update.rs; keep the key off GitHub.
"""
import hashlib, json, pathlib, re, subprocess, sys

key, notes, d = sys.argv[1], pathlib.Path(sys.argv[2]).read_text().strip(), pathlib.Path(sys.argv[3])
files, versions = {}, set()
for f in sorted(d.glob("couchfin-*.tar.gz")):
    m = re.fullmatch(r"couchfin-(\d+\.\d+\.\d+)-((?:linux|windows)-x86_64)\.tar\.gz", f.name)
    if m:
        versions.add(m[1])
        data = f.read_bytes()
        files[m[2]] = {"name": f.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
if len(versions) != 1 or len(files) != 2:
    sys.exit(f"expected one version for two systems, found {versions} {list(files)}")
(d / "update.json").write_text(json.dumps({"version": versions.pop(), "notes": notes, "files": files}, indent=1) + "\n")
subprocess.check_call(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                       "-in", d / "update.json", "-out", d / "update.json.sig"])
print((d / "update.json").read_text())
