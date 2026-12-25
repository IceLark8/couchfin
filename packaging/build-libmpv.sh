#!/bin/bash
# build-libmpv.sh WORKDIR: build the video library for the Linux package.
# Pinned versions, and only what the app uses: fewer parsers of untrusted files.
# Needs git, meson, ninja, nasm, a C/C++ compiler and the headers of OpenSSL,
# FriBidi, HarfBuzz, Fontconfig, PipeWire, PulseAudio, ALSA, VA-API, EGL, DRM,
# X11 and libdisplay-info. Result: WORKDIR/out/lib/libmpv.so.2
set -euo pipefail
MPV=v0.42.0 PLACEBO=v7.387.0 ASS=0.17.5 FFMPEG=n8.1.4 DAV1D=1.5.5 NV=n13.0.19.1
work=$(realpath -m "$1") out="$work/out"
mkdir -p "$work"; cd "$work"
get() { # NAME TAG URL
    [ -d "$1-$2" ] || git clone -q -c advice.detachedHead=false --depth 1 --recurse-submodules --shallow-submodules -b "$2" "$3" "$1-$2"
}
get mpv $MPV https://github.com/mpv-player/mpv
get libplacebo $PLACEBO https://github.com/haasn/libplacebo
get libass $ASS https://github.com/libass/libass
get ffmpeg $FFMPEG https://github.com/FFmpeg/FFmpeg
get dav1d $DAV1D https://github.com/videolan/dav1d
get nv $NV https://github.com/FFmpeg/nv-codec-headers
export PKG_CONFIG_PATH="$out/lib/pkgconfig" CFLAGS="-O2 -fPIC -fstack-protector-strong -D_FORTIFY_SOURCE=2" CXXFLAGS="-O2 -fPIC"
flags=(--prefix "$out" --libdir lib --buildtype release --wrap-mode nofallback)
static=("${flags[@]}" -Ddefault_library=static)
part() { # NAME DIR ARGS...: one meson project
    local n=$1 d=$2; shift 2
    [ -d "b-$n" ] || meson setup "b-$n" "$d" "$@"
    ninja -C "b-$n" install
}
make -s -C "nv-$NV" PREFIX="$out" install
part dav1d "dav1d-$DAV1D" "${static[@]}" -Denable_tools=false -Denable_tests=false
part libass "libass-$ASS" "${static[@]}"
part libplacebo "libplacebo-$PLACEBO" "${static[@]}" -Ddemos=false -Dvulkan=disabled -Dopengl=enabled \
    -Dshaderc=disabled -Dglslang=disabled -Dlcms=disabled -Dlibdovi=disabled -Dunwind=disabled
if [ ! -f "$out/lib/libavcodec.a" ]; then
    (cd "ffmpeg-$FFMPEG" && ./configure --prefix="$out" --enable-static --disable-shared --enable-pic --enable-gpl \
        --enable-version3 --disable-programs --disable-doc --disable-avdevice --disable-encoders --disable-muxers \
        --disable-autodetect --enable-pthreads --enable-zlib --enable-openssl --enable-libdav1d --enable-ffnvcodec \
        --enable-nvdec --enable-cuvid --enable-vaapi --enable-libdrm --disable-protocols \
        --enable-protocol=file,pipe,data,crypto,tcp,tls,http,https,httpproxy,hls,cache \
        --extra-cflags="-fstack-protector-strong" && make -s -j"$(nproc)" && make -s install)
fi
# libplacebo has C++ inside, which its static form does not tell mpv. "defs"
# makes anything still missing an error here instead of on someone's TV.
part mpv "mpv-$MPV" "${flags[@]}" -Dc_link_args="-Wl,--push-state,--no-as-needed,-lstdc++,--pop-state,-z,defs" --auto-features disabled -Dlibmpv=true -Dcplayer=false -Dgpl=true -Dbuild-date=false -Dlua=disabled \
    -Diconv=enabled -Dzlib=enabled -Dalsa=enabled -Dpipewire=enabled -Dpulse=enabled -Dgl=enabled -Dplain-gl=enabled \
    -Degl=enabled -Degl-x11=enabled -Dx11=enabled -Ddrm=enabled -Dvector=enabled \
    -Dvaapi=enabled -Dvaapi-x11=enabled -Dvaapi-drm=enabled \
    -Dcuda-hwaccel=enabled -Dcuda-interop=enabled
ls -l "$out/lib/libmpv.so.2"
