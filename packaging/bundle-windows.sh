#!/bin/bash
# bundle-windows.sh EXE LIBMPV_DLL OUT: the folder that goes to Windows users.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rm -rf "$3"; mkdir -p "$3"
cp "$1" "$3/couchfin.exe"; cp "$2" "$3/libmpv-2.dll"
cp "$here/README.txt" "$3/"; cp "$here/../LICENSE" "$3/LICENSE.txt"; cp -r "$here/licenses" "$3/"
