#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Couchfin: a Jellyfin client made for a controller and a sofa.
mod api;
mod app;
mod config;
mod input;
mod load;
mod mpv;
mod osk;
mod player;
mod sheet;
#[cfg(feature = "testpad")]
mod testpad;
mod ui;
mod update;

use anyhow::{Result, anyhow};
use egui_glow::glow::{self, HasContext};
use sdl2::video::{FullscreenType, GLProfile};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    mpv::safe_dll_search();
    update::remember_place();
    // The window and everything else is closed again before a restart.
    if let Err(e) = run().and_then(|again| if again { update::restart() } else { Ok(()) }) {
        eprintln!("{e:#}");
        let _ = sdl2::messagebox::show_simple_message_box(
            sdl2::messagebox::MessageBoxFlag::ERROR,
            "Couchfin could not start",
            &format!("{e:#}"),
            None,
        );
        std::process::exit(1);
    }
}

/// True when the app should start again, after an update.
fn run() -> Result<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help") {
        println!("couchfin [--windowed] [--server ADDRESS] [--log]");
        return Ok(false);
    }
    let windowed = args.iter().any(|a| a == "--windowed");
    let server = args.iter().position(|a| a == "--server").and_then(|i| args.get(i + 1)).cloned();

    let e = |s: String| anyhow!(s);
    sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
    // The bottom face button always confirms, whatever is printed on it.
    sdl2::hint::set("SDL_GAMECONTROLLER_USE_BUTTON_LABELS", "0");
    sdl2::hint::set("SDL_APP_NAME", "Couchfin");
    let sdl = sdl2::init().map_err(e)?;
    let video = sdl.video().map_err(e)?;
    let gl_attr = video.gl_attr();
    gl_attr.set_context_profile(GLProfile::Core);
    gl_attr.set_context_version(3, 2);
    gl_attr.set_double_buffer(true);
    // Start at the screen's own size, so full screen is right even where no
    // window manager resizes the window afterwards.
    let (w, h) = match video.desktop_display_mode(0) {
        Ok(m) if !windowed => (m.w as u32, m.h as u32),
        _ => (1600, 900),
    };
    let mut wb = video.window("Couchfin", w, h);
    wb.opengl().position_centered().resizable().allow_highdpi();
    if !windowed {
        wb.fullscreen_desktop();
    }
    let mut window = wb.build()?;
    let _gl_ctx = window.gl_create_context().map_err(e)?;
    let _ = video.gl_set_swap_interval(1);
    sdl.mouse().show_cursor(false);
    let gl = Arc::new(unsafe { glow::Context::from_loader_function(|s| video.gl_get_proc_address(s) as *const _) });
    let mut painter = egui_glow::Painter::new(gl.clone(), "", None, true).map_err(|e| anyhow!("{e}"))?;

    ui::set_max_side(unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } as u32);

    // SDL has set itself up by now, and no other thread is running yet.
    mpv::plain_numbers();
    let mut input = input::Input::new(sdl.game_controller().map_err(e)?);
    let mut events = sdl.event_pump().map_err(e)?;
    let mut ui = ui::Ui::new();
    let mut app = app::App::new(config::Config::load(), server);
    #[cfg(feature = "testpad")]
    let mut test = testpad::TestPad::from_env();

    let (start, mut last, mut drawn) = (Instant::now(), Instant::now(), Instant::now());
    let (mut awake, mut pointer) = (false, false);
    let mut size = (0, 0);
    loop {
        #[cfg(feature = "testpad")]
        if let Some(t) = &mut test {
            t.step();
        }
        for ev in events.poll_iter() {
            if matches!(ev, sdl2::event::Event::Window { .. }) {
                load::mark_dirty();
            }
            input.event(ev);
        }
        if std::mem::take(&mut input.toggle_fullscreen) {
            let to = if window.fullscreen_state() == FullscreenType::Off { FullscreenType::Desktop } else { FullscreenType::Off };
            let _ = window.set_fullscreen(to);
        }
        let mut inputs = input.take();
        let now = Instant::now();
        let secs = (now - start).as_secs_f64();
        // Mouse positions are in window units, which can be larger than pixels.
        let scale = window.drawable_size().0 as f32 / window.size().0.max(1) as f32;
        if ui.mouse_input(std::mem::take(&mut input.mouse), &mut inputs, scale, secs) {
            input.toggle_fullscreen = true;
        }
        let dt = (now - last).as_secs_f32().min(0.1);
        last = now;
        let had_input = !inputs.is_empty();
        app.update(&inputs, dt);
        if input.quit || app.quit {
            break;
        }
        let film = app.player.as_ref().is_some_and(|p| p.playing());
        if ui.pointer_shown(film, secs) != pointer {
            pointer = !pointer;
            sdl.mouse().show_cursor(pointer);
        }
        // Keep the TV awake only while something is playing.
        let playing = app.player.as_ref().is_some_and(|p| p.playing());
        if playing != awake {
            awake = playing;
            if playing { video.disable_screen_saver() } else { video.enable_screen_saver() }
        }

        let frame = app.player.as_ref().is_some_and(|p| p.mpv.frame_ready());
        let px = window.drawable_size();
        let overlay = app.player.as_mut().is_some_and(|p| p.overlay_changed());
        let dirty = load::take_dirty();
        if !(frame || overlay || dirty || had_input || ui.moving || px != size) || px.0 == 0 || px.1 == 0 {
            std::thread::sleep(Duration::from_millis(3));
            continue;
        }
        size = px;

        // Animations run on time between drawn frames, not between polls.
        let fdt = (now - drawn).as_secs_f32().min(0.05);
        drawn = now;
        ui.pad = input.pad;
        ui.begin(px, secs, fdt);
        app.draw(&mut ui);
        ui.end();
        let mut out = ui.ctx.end_pass();
        let prims = ui.ctx.tessellate(out.shapes, out.pixels_per_point);

        if let Some(p) = app.player.as_ref().filter(|p| p.has_video()) {
            // mpv expects default GL state, which egui leaves changed.
            unsafe {
                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                gl.use_program(None);
                gl.active_texture(glow::TEXTURE0);
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            }
            p.mpv.render(px.0 as i32, px.1 as i32);
        } else {
            painter.clear([px.0, px.1], [0.0, 0.0, 0.0, 1.0]);
        }
        painter.paint_and_update_textures([px.0, px.1], out.pixels_per_point, &prims, &mut out.textures_delta);
        #[cfg(feature = "testpad")]
        if let Some(t) = &mut test {
            t.capture(&gl, px);
        }
        window.gl_swap_window();
        if let Some(p) = &app.player {
            p.mpv.swapped();
        }
    }
    app.shutdown();
    painter.destroy();
    Ok(app.restart)
}
