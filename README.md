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

1. Raise the version in `Cargo.toml` (and `Cargo.lock`), write what is new in `release/notes.txt`, push. GitHub
   tests and builds that commit (`.github/workflows/build.yml`) and leaves the packages in a draft release.
2. Download the two `.tar.gz` of the draft into a folder, try them, and sign:
   `packaging/sign-release.py KEY.pem release/notes.txt FOLDER`. Copy `update.json` and `update.json.sig` from
   there to `release/` and push. `publish.yml` checks them against the draft and makes it public.

The key is kept off GitHub. The app accepts only updates signed with it; its public half is in `src/update.rs`, and
forks need their own. After changing a version in `packaging/build-libmpv.sh`, run `packaging/licenses.py`.

## Licence

GPL-3.0, see `LICENSE`. The font Inter is under the SIL Open Font License, see `assets/Inter-LICENSE.txt`.
