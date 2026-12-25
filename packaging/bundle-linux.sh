#!/bin/bash
# bundle-linux.sh BINARY LIBMPV OUT: put the app next to libmpv and what it needs.
# LIBMPV is the libmpv.so.2 that build-libmpv.sh made.
# Libraries tied to the host (glibc, graphics, windowing, sound servers and
# whatever GPU drivers also load) are left out on purpose.
set -euo pipefail
bin=$1 mpv=$2 out=$3 here=$(cd "$(dirname "$0")" && pwd)
host='^(ld-linux.*|lib(c|m|dl|rt|pthread|resolv|util|gcc_s|stdc\+\+|GL|EGL|GLX|GLdispatch|OpenGL|GLESv2|drm|gbm|vulkan|X11|X11-xcb|Xau|Xdmcp|Xext|Xfixes|Xrandr|Xrender|Xi|Xcursor|Xinerama|xcb.*|wayland-.*|xkbcommon|z|expat|fontconfig|freetype|harfbuzz|glib-2\.0|gobject-2\.0|gio-2\.0|gmodule-2\.0|asound|pulse|pulsecommon.*|pipewire-.*|dbus-1|systemd|udev|selinux|mount|blkid|uuid|ffi|pcre2-8|va|va-.*|elf|cap)\.so.*)$'
rm -rf "$out"; mkdir -p "$out/lib"
cp "$bin" "$out/couchfin"; cp "$here/install.sh" "$here/README.txt" "$here/../assets/icon.png" "$out/"
cp "$here/../LICENSE" "$out/LICENSE.txt"; cp -r "$here/licenses" "$out/licenses"
# Follow each library to what it needs, but not past those the host provides:
# their own needs are the host's business too.
take() {
    local f=$1 n p
    for n in $(patchelf --print-needed "$f"); do
        [[ $n =~ $host || -e $out/lib/$n ]] && continue
        p=$(ldd "$mpv" | awk -v n="$n" '$1==n{print $3}')
        [ -f "$p" ] || { echo "missing $n" >&2; exit 1; }
        cp -L "$p" "$out/lib/$n"
        take "$p"
    done
}
cp -L "$mpv" "$out/lib/libmpv.so.2"
take "$mpv"
chmod 755 "$out"/lib/*
strip --strip-unneeded "$out"/lib/*
for f in "$out"/lib/*; do patchelf --set-rpath '$ORIGIN' "$f"; done
