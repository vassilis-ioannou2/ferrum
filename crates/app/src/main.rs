// Do not open a console window next to the application on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::{NativeOptions, Renderer, egui};
use ferrum_app::settings::{MIN_WINDOW, Settings, Storage};
use ferrum_app::{FerrumApp, icon};
use std::cell::Cell;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
Ferrum, a chess analysis application with its own engine.

Usage: ferrum [FILE]

  FILE        a PGN or FEN file to open
  --help      show this text
  --version   show the version

Environment:
  FERRUM_RENDERER=opengl|gpu   choose how the window is drawn, in case the
                               automatic choice causes problems
";

/// Opens the window and returns when it is closed. `started` tells whether it
/// got as far as showing the application.
fn run(renderer: Renderer, file: Option<PathBuf>, started: &Cell<bool>) -> eframe::Result {
    let storage = Storage::standard();
    let settings = storage.settings.as_deref().map(Settings::load).unwrap_or_default();
    // The application folders of a Mac bring their own icon.
    let bundled = cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|path| path.ends_with("Contents/MacOS/Ferrum"));
    let icon = if bundled { egui::IconData::default() } else { icon::render(256) };
    let options = NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_title("Ferrum")
            .with_app_id("ferrum")
            .with_icon(icon)
            .with_inner_size(settings.window)
            .with_maximized(settings.maximized)
            .with_min_inner_size(MIN_WINDOW),
        ..Default::default()
    };
    eframe::run_native(
        "Ferrum",
        options,
        Box::new(move |cc| {
            started.set(true);
            #[cfg(target_os = "macos")]
            remove_services();
            let mut app = FerrumApp::new(&cc.egui_ctx, storage).with_sound();
            if let Some(path) = file {
                app.open_path(&cc.egui_ctx, &path);
            }
            Ok(Box::new(app))
        }),
    )
}

/// Takes "Services" out of the menu. When the first shortcut is used, macOS would ask other
/// programs what belongs there, and the window can stand still for seconds.
#[cfg(target_os = "macos")]
fn remove_services() {
    let Some(thread) = objc2::MainThreadMarker::new() else { return };
    let application = objc2_app_kit::NSApplication::sharedApplication(thread);
    let Some(services) = application.servicesMenu() else { return };
    if let Some(menu) = application.mainMenu().and_then(|bar| bar.itemAtIndex(0)?.submenu()) {
        let place = menu.indexOfItemWithSubmenu(Some(&services));
        if place >= 0 {
            menu.removeItemAtIndex(place);
        }
    }
    application.setServicesMenu(None);
}

/// Shows an error even if there is no console and no window.
fn complain(message: &str) {
    eprintln!("ferrum: {message}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Ferrum")
        .set_description(message)
        .show();
}

/// Without this, an internal error would close the window without a word.
/// Errors on other threads do not concern the window and are handled there.
fn report_crashes() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        print(info);
        if std::thread::current().name() == Some("main") {
            let message = format!(
                "Ferrum has to close because of an internal error. The game will be back at the \
                 next start.\n\n{info}"
            );
            if cfg!(target_os = "macos") {
                // Macs only allow it here. The system itself shows the dialog.
                complain(&message);
            } else {
                // On its own thread, since the dialog would otherwise process window
                // events that the interrupted application cannot handle.
                let _ = std::thread::spawn(move || complain(&message)).join();
            }
        }
    }));
}

fn main() -> ExitCode {
    let mut file = None;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--help" | "-h") => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("--version" | "-V") => {
                println!("Ferrum {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => file = file.or(Some(PathBuf::from(arg))),
        }
    }

    report_crashes();
    // Windows always has DirectX, but often no OpenGL, for example in virtual
    // machines. Macs have Metal, and OpenGL is only there for old programs. On
    // Linux it is the other way round: OpenGL works everywhere, whereas Vulkan
    // leaves the window black on some remote desktops.
    let renderers = match std::env::var("FERRUM_RENDERER").as_deref() {
        Ok("gpu") => &[Renderer::Wgpu][..],
        Ok("opengl") => &[Renderer::Glow],
        _ if cfg!(any(windows, target_os = "macos")) => &[Renderer::Wgpu, Renderer::Glow],
        _ => &[Renderer::Glow, Renderer::Wgpu],
    };
    let mut problems = Vec::new();
    for renderer in renderers {
        let started = Cell::new(false);
        match run(*renderer, file.clone(), &started) {
            Ok(()) => return ExitCode::SUCCESS,
            Err(error) if started.get() => {
                complain(&format!("The window had to be closed because of an error.\n\n{error}"));
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("ferrum: cannot draw with {renderer}: {error}");
                problems.push(error.to_string());
            }
        }
    }
    let reasons = problems.join("\n");
    complain(&format!(
        "Ferrum could not open a window. Updating the graphics driver may help.\n\n{reasons}"
    ));
    ExitCode::FAILURE
}
