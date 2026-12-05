// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod commands;
mod update;
mod watcher;

use tauri::{WebviewUrl, WebviewWindowBuilder};

enum Mode {
    /// The launcher window.
    Main,
    /// Started by roblox.com's Play button: a small progress window, then Roblox.
    Launch(Option<String>),
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match args.first().map(String::as_str) {
        Some("--watcher") => std::process::exit(watcher::run(args.get(1))),
        Some("--unregister") => {
            fs_core::session::recover_if_orphaned();
            let _ = fs_core::protocol::unregister();
            return;
        }
        Some("--register") => {
            if let Ok(exe) = std::env::current_exe() {
                if let Err(e) = fs_core::protocol::register(&exe) {
                    fs_core::log(format!("--register failed: {e:#}"));
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("-player") => Mode::Launch(args.get(1).cloned()),
        Some(a) if fs_core::launch::is_launch_uri(a) => Mode::Launch(Some(a.to_string())),
        _ => Mode::Main,
    };

    fs_core::session::recover_if_orphaned();
    if let Ok(exe) = std::env::current_exe() {
        fs_core::protocol::heal(&exe);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(commands::AppData::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::save_config,
            commands::apply_preset,
            commands::check_update,
            commands::launch,
            commands::launch_place,
            commands::home_feed,
            commands::home_search,
            commands::home_game,
            commands::home_pin,
            commands::home_forget,
            commands::fonts_list,
            commands::fonts_use,
            commands::cursors_list,
            commands::cursors_use,
            commands::packs_list,
            account::account_sign_in,
            account::account_sign_out,
            account::join_friend,
            commands::flags_parse,
            commands::flags_read_file,
            commands::flags_export_text,
            commands::flags_export_file,
            commands::list_processes,
            commands::list_display_modes,
            commands::mods_list,
            commands::mods_import,
            commands::mods_remove,
            commands::mods_set_font,
            commands::set_protocol,
            commands::clean_cache,
            commands::open_folder,
        ])
        .setup(move |app| {
            {
                use tauri::Manager;
                let data = app.state::<commands::AppData>();
                *data.version.lock().unwrap() = app.package_info().version.to_string();
            }
            match &mode {
                Mode::Main => {
                    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                        .title("Featherstrap")
                        .inner_size(1040.0, 664.0)
                        .min_inner_size(900.0, 600.0)
                        .decorations(false)
                        .shadow(true)
                        .center()
                        .build()?;
                    update::check_in_background(app.handle().clone());
                }
                Mode::Launch(uri) => {
                    WebviewWindowBuilder::new(app, "launch", WebviewUrl::App("index.html".into()))
                        .title("Featherstrap")
                        // The page reads the hash to show only the progress view.
                        .initialization_script("if (location.hash !== '#launch') { location.hash = '#launch'; }")
                        .inner_size(440.0, 190.0)
                        .resizable(false)
                        .decorations(false)
                        .shadow(true)
                        .center()
                        .build()?;
                    commands::start_launch(app.handle().clone(), uri.clone());
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Featherstrap could not start");
}
