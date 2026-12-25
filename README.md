# Couchfin

A Jellyfin client for a controller and a sofa. Rust, SDL2 (window, controllers), OpenGL through
egui's painter (interface) and libmpv (video). One code base for Linux and Windows.

- `src/app.rs` screens and navigation, `src/player.rs` playback screen, `src/ui.rs` drawing helpers
- `src/api.rs` Jellyfin HTTP calls (10.10+ and 12.x), `src/mpv.rs` libmpv loaded at run time
- Users' guide: `packaging/README.txt`

## Build

Linux: `cargo build --release`, then `packaging/bundle-linux.sh target/release/couchfin dist/couchfin-linux`
(needs cmake, a C compiler, libmpv2, patchelf and SDL's development headers for X11, Wayland and udev).

Windows from Linux: `cargo build --release --target x86_64-pc-windows-gnu` with mingw-w64, and put
`libmpv-2.dll` (from an mpv-dev package at sourceforge.net/projects/mpv-player-windows) beside the exe.

## Test

`cargo test`. For scripted runs through a virtual controller, build with `--features testpad` and set
`COUCHFIN_SCRIPT="wait 3000; press a; shot /tmp/a.png; quit"` (steps are listed in `src/testpad.rs`).
