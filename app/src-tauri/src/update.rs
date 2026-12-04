//! Self-update. Releases are built by GitHub Actions and signed; the app checks the latest
//! one at start, verifies the signature against the public key in tauri.conf.json, runs
//! the installer quietly and restarts.

use serde_json::json;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

fn tell(app: &AppHandle, state: &str, version: Option<&str>, message: Option<&str>) {
    let _ = app.emit("update-status", json!({ "state": state, "version": version, "message": message }));
}

/// Only a copy put in place by the installer can be replaced by the installer. A loose
/// exe (a developer build, a copy on the desktop) is left alone.
fn installed_copy() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("uninstall.exe").exists()))
        .unwrap_or(false)
}

pub fn check_in_background(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        // Let the window load first, so it can show what is happening.
        tokio_sleep(3500).await;
        if !installed_copy() {
            tell(&app, "none", None, None);
            return;
        }
        tell(&app, "checking", None, None);
        let updater = match app.updater() {
            Ok(u) => u,
            Err(e) => {
                fs_core::log(format!("update: not available ({e})"));
                tell(&app, "none", None, None);
                return;
            }
        };
        match updater.check().await {
            Ok(Some(update)) => {
                let version = update.version.clone();
                if crate::commands::is_launching() {
                    // Never pull the app out from under a game that is starting.
                    tell(&app, "none", None, None);
                    return;
                }
                fs_core::log(format!("update: installing {version}"));
                tell(&app, "downloading", Some(&version), Some("Downloading the new version."));
                match update.download_and_install(|_, _| {}, || {}).await {
                    Ok(()) => {
                        tell(&app, "installing", Some(&version), Some("Restarting."));
                        app.restart();
                    }
                    Err(e) => {
                        fs_core::log(format!("update: failed: {e}"));
                        tell(&app, "error", Some(&version), Some("Couldn't install the update. Featherstrap will try again next time."));
                    }
                }
            }
            Ok(None) => tell(&app, "none", None, None),
            Err(e) => {
                // Offline, or GitHub unreachable: not worth a message.
                fs_core::log(format!("update: check failed: {e}"));
                tell(&app, "none", None, None);
            }
        }
    });
}

async fn tokio_sleep(ms: u64) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        let _ = tx.send(());
    });
    let _ = tauri::async_runtime::spawn_blocking(move || rx.recv()).await;
}
