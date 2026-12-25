#!/bin/bash
# bundle-linux.sh BINARY OUT: put the app next to libmpv and what it needs.
# Libraries tied to the host (glibc, graphics, windowing, sound servers and
# whatever GPU drivers also load) are left out on purpose.
set -euo pipefail
bin=$1 out=$2 here=$(cd "$(dirname "$0")" && pwd)
host='^(ld-linux.*|lib(c|m|dl|rt|pthread|resolv|util|gcc_s|stdc\+\+|GL|EGL|GLX|GLdispatch|OpenGL|GLESv2|drm|gbm|vulkan|X11|X11-xcb|Xau|Xdmcp|Xext|Xfixes|Xrandr|Xrender|Xi|Xcursor|Xinerama|xcb.*|wayland-.*|xkbcommon|z|expat|fontconfig|freetype|harfbuzz|glib-2\.0|gobject-2\.0|gio-2\.0|gmodule-2\.0|asound|pulse|pulsecommon.*|pipewire-.*|dbus-1|systemd|udev|selinux|mount|blkid|uuid|ffi|pcre2-8|va|va-.*|elf|cap)\.so.*)$'
rm -rf "$out"; mkdir -p "$out/lib"
cp "$bin" "$out/couchfin"; cp "$here/install.sh" "$here/README.txt" "$here/../assets/icon.png" "$out/"
mpv=$(ldconfig -p | awk '/libmpv\.so\.2 .*x86-64/{print $NF; exit}')
cp -L "$mpv" "$out/lib/"
ldd "$mpv" | awk '$2=="=>" && $3 ~ /^\//{print $1, $3}' | while read -r n p; do
    [[ $n =~ $host ]] || cp -L "$p" "$out/lib/$n"
done
for f in "$out"/lib/*; do patchelf --set-rpath '$ORIGIN' "$f"; done
