# Couchfin

A Jellyfin client for a controller and a sofa. Keyboard and mouse work too. Rust, SDL2 (window, controllers), OpenGL through
egui's painter (interface) and libmpv (video). One code base for Linux and Windows.

- `src/app.rs` screens and navigation, `src/player.rs` playback screen, `src/ui.rs` drawing helpers
- `src/api.rs` Jellyfin HTTP calls (10.10+ and 12.x), `src/mpv.rs` libmpv loaded at run time
- Users' guide: `packaging/README.txt`

## Install

Packages for both systems are under [Releases](https://github.com/IceLark8/couchfin/releases). Unpack, then
run `install.sh` on Linux or `couchfin.exe` on Windows. The app updates itself from there and asks first.

## Privacy

The app talks to your Jellyfin server, and to GitHub to look for updates (can be turned off). Nothing else.
The sign-in is kept in the settings folder, readable by its owner only.

## Build

Linux: `packaging/build-libmpv.sh /tmp/mpv` once for the video library, `cargo build --release`, then
`packaging/bundle-linux.sh target/release/couchfin /tmp/mpv/out/lib/libmpv.so.2 dist/couchfin-linux`
(needs cmake, a C compiler, patchelf and SDL's development headers for X11, Wayland and udev).

Windows from Linux: `cargo build --release --target x86_64-pc-windows-gnu` with mingw-w64, and put
`libmpv-2.dll` (from an mpv-dev package at sourceforge.net/projects/mpv-player-windows) beside the exe.

## Test

`cargo test`. For scripted runs through a virtual controller, build with `--features testpad` and set
`COUCHFIN_SCRIPT="wait 3000; press a; shot /tmp/a.png; quit"` (steps are listed in `src/testpad.rs`).

## Release

Raise the version in `Cargo.toml`, build both packages, and put `couchfin-VERSION-linux-x86_64.tar.gz` and
`couchfin-VERSION-windows-x86_64.tar.gz` in one folder, each with one folder inside. Then
`packaging/sign-release.py KEY.pem NOTES.txt FOLDER` writes `update.json` and its signature. Upload all of it to
a GitHub release tagged `vVERSION`. The app accepts only updates signed with the key whose public half is in
`src/update.rs`; forks need their own.

## Licence

GPL-3.0, see `LICENSE`. The font Inter is under the SIL Open Font License, see `assets/Inter-LICENSE.txt`.
