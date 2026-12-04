//! Signing in to Roblox, and the commands that need it.
//!
//! The user signs in on Roblox's own page in a separate window. That window is not given
//! access to any Featherstrap command. Once Roblox has set its session cookie, the backend
//! reads it from the web view's cookie store, checks it, keeps it in memory, and closes the
//! window. The cookie is only ever sent to https://*.roblox.com (see fs_core::account).

use crate::commands::{start_launch, AppData};
use fs_core::{account, deployment, paths};
use std::sync::atomic::Ordering;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const LOGIN_WINDOW: &str = "roblox-login";
const COOKIE_NAME: &str = ".ROBLOSECURITY";

fn signed_out_marker() -> std::path::PathBuf {
    paths::base().join("signed_out")
}

/// The session cookie from the app's web view store, if Roblox has set one.
/// Must not run on the main thread (WebView2 would deadlock).
fn read_cookie(window: &WebviewWindow) -> Option<String> {
    let url = "https://www.roblox.com/".parse().ok()?;
    window
        .cookies_for_url(url)
        .ok()?
        .into_iter()
        .find(|c| c.name() == COOKIE_NAME)
        .map(|c| c.value().to_string())
        .filter(|v| account::valid_cookie(v))
}

/// The session to use for this request: the one in memory, or one left in the web view
/// store by an earlier run, unless the user signed out.
pub fn current_session(app: &AppHandle, data: &AppData) -> Option<String> {
    if let Some(c) = data.session.lock().unwrap().clone() {
        return Some(c);
    }
    if data.signed_out.load(Ordering::SeqCst) || signed_out_marker().exists() {
        return None;
    }
    let found = app.get_webview_window("main").and_then(|w| read_cookie(&w));
    if let Some(c) = &found {
        *data.session.lock().unwrap() = Some(c.clone());
    }
    found
}

pub fn forget_session(data: &AppData) {
    *data.session.lock().unwrap() = None;
}

#[tauri::command]
pub async fn account_sign_in(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(LOGIN_WINDOW) {
        let _ = w.set_focus();
        return Ok(());
    }
    let url = "https://www.roblox.com/login".parse().map_err(|_| "bad sign-in address".to_string())?;
    let handle = app.clone();
    WebviewWindowBuilder::new(&app, LOGIN_WINDOW, WebviewUrl::External(url))
        .title("Sign in to Roblox")
        .inner_size(500.0, 780.0)
        .center()
        // Signing in only ever needs secure pages.
        .on_navigation(|url| matches!(url.scheme(), "https" | "about" | "blob" | "data"))
        .on_page_load(move |window, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let on_roblox = payload.url().host_str().map(|h| h == "roblox.com" || h.ends_with(".roblox.com")).unwrap_or(false);
            if !on_roblox {
                return;
            }
            let (app, window) = (handle.clone(), window.clone());
            // Off the main thread: reading cookies there would deadlock.
            std::thread::spawn(move || {
                let Some(cookie) = read_cookie(&window) else { return };
                let Ok(http) = deployment::client() else { return };
                // Roblox also sets cookies for visitors; only a session that names a user counts.
                if account::whoami(&http, &cookie).is_err() {
                    return;
                }
                let data = app.state::<AppData>();
                *data.session.lock().unwrap() = Some(cookie);
                data.signed_out.store(false, Ordering::SeqCst);
                let _ = std::fs::remove_file(signed_out_marker());
                fs_core::log("account: signed in");
                let _ = app.emit("account-changed", ());
                let _ = window.close();
            });
        })
        .build()
        .map_err(|e| format!("Couldn't open the sign-in window ({e})."))?;
    Ok(())
}

#[tauri::command]
pub async fn account_sign_out(app: AppHandle, data: State<'_, AppData>) -> Result<(), String> {
    forget_session(&data);
    data.signed_out.store(true, Ordering::SeqCst);
    let _ = std::fs::create_dir_all(paths::base());
    let _ = std::fs::write(signed_out_marker(), b"");
    // Remove the cookie from the app's web view as well, so the next sign-in starts clean.
    if let Some(w) = app.get_webview_window("main") {
        if let Ok(url) = "https://www.roblox.com/".parse() {
            for c in w.cookies_for_url(url).unwrap_or_default().into_iter().filter(|c| c.name() == COOKIE_NAME) {
                let _ = w.delete_cookie(c);
            }
        }
    }
    if let Some(w) = app.get_webview_window(LOGIN_WINDOW) {
        let _ = w.close();
    }
    fs_core::log("account: signed out");
    let _ = app.emit("account-changed", ());
    Ok(())
}

/// Starts Roblox into a friend's game, in their server when Roblox shared which one.
#[tauri::command]
pub fn join_friend(app: AppHandle, place_id: u64, server_id: Option<String>) -> Result<(), String> {
    if place_id == 0 {
        return Err("That friend isn't in a game you can join.".into());
    }
    let server = server_id.filter(|s| s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    let uri = match server {
        Some(s) => format!("roblox://experiences/start?placeId={place_id}&gameInstanceId={s}"),
        None => format!("roblox://experiences/start?placeId={place_id}"),
    };
    start_launch(app, Some(uri));
    Ok(())
}
