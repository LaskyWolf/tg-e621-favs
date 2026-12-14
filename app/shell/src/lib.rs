//! The desktop shell: starts the program's server, shows its page in one window, and opens the Fur Affinity and X
//! windows when the program asks for them.
pub mod browsers;
pub mod fa;
mod locked;
pub mod paths;
pub mod server_link;
pub mod update;
pub mod urls;
pub mod x;

use browsers::TauriBrowsers;
use std::{path::PathBuf, sync::Arc};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent, webview::NewWindowResponse};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;
use url::Url;

/// The folder the program keeps its files in (`TLB_DATA`).
pub struct DataDir(pub PathBuf);

/// The running server, stopped before the program quits.
#[derive(Default)]
struct Running(std::sync::Mutex<Option<server_link::Server>>);

const TITLE: &str = "Yiff 'Em All";

pub fn run() {
    let data = match prepare_data_dir() {
        Ok(data) => data,
        Err(error) => return eprintln!("[developer] {TITLE} could not start: {error:#}"),
    };
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize(); // best effort: the window is only being brought forward
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        // The plugin's own link script would catch target="_blank" clicks and ask for an IPC permission the page
        // doesn't have, so the click was dropped. Without it, WebKit's new-window request reaches `open_outside`.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .manage(locked::Reports::default())
        .manage(DataDir(data.clone()))
        .manage(Running::default())
        .invoke_handler(tauri::generate_handler![locked::page_state])
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, WindowEvent::Destroyed) {
                let app = window.app_handle().clone();
                let server = app.state::<Running>().0.lock().ok().and_then(|mut slot| slot.take());
                tauri::async_runtime::spawn(async move {
                    if let Some(server) = server {
                        server.stop().await;
                    }
                    app.exit(0);
                });
            }
        })
        .setup(|app| {
            let app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = start(&app).await {
                    let message = format!("{error:#}");
                    eprintln!("[developer] {TITLE} could not start: {message}");
                    let shown = app.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        shown.dialog().message(message).title("Yiff 'Em All could not start").kind(MessageDialogKind::Error).blocking_show()
                    })
                    .await;
                    app.exit(1);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(|_, _| {}),
        Err(error) => eprintln!("[developer] {TITLE} could not start: {error}"),
    }
}

/// Creates the data folder and exports it as `TLB_DATA` for the core.
fn prepare_data_dir() -> anyhow::Result<PathBuf> {
    use anyhow::Context;
    let config = dirs::config_dir().context("this system has no per-user config folder")?;
    let data = paths::data_dir(&config, std::env::var("TLB_DATA").ok().as_deref());
    std::fs::create_dir_all(&data).with_context(|| format!("cannot create {}", data.display()))?;
    // SAFETY: runs first thing in `run`, before any other thread exists.
    unsafe { std::env::set_var("TLB_DATA", &data) };
    Ok(data)
}

/// `YIFF_WEB_DIST`, else the page bundled next to the program, else (debug builds) the repository's `web/dist`.
fn web_dist(app: &AppHandle) -> anyhow::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("YIFF_WEB_DIST") {
        return Ok(dir.into());
    }
    let bundled = app.path().resource_dir()?.join("web-dist");
    if bundled.exists() || !cfg!(debug_assertions) {
        return Ok(bundled);
    }
    Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/dist"))
}

async fn start(app: &AppHandle) -> anyhow::Result<()> {
    let data = app.state::<DataDir>().0.clone();
    let server = server_link::start_server(data, web_dist(app)?, Arc::new(TauriBrowsers(app.clone()))).await?;
    let port = server.port;
    if let Ok(mut slot) = app.state::<Running>().0.lock() {
        *slot = Some(server);
    }
    let origin = Url::parse(&format!("http://127.0.0.1:{port}"))?;
    let (nav, external) = (origin.clone(), app.clone());
    let opener = app.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(origin))
        .title(TITLE)
        .inner_size(1280.0, 860.0)
        .min_inner_size(800.0, 600.0)
        .on_navigation(move |url| {
            let own = urls::is_own_page(url, &nav);
            if !own {
                open_outside(&external, url);
            }
            own
        })
        .on_new_window(move |url, _| {
            open_outside(&opener, &url);
            NewWindowResponse::Deny
        })
        .build()?;
    tauri::async_runtime::spawn(update::offer(app.clone()));
    Ok(())
}

fn open_outside(app: &AppHandle, url: &Url) {
    let host = url.host_str().unwrap_or("a link");
    if !urls::opens_externally(url) {
        eprintln!("[developer] A link to {host} was not opened: only https links go to the browser.");
        return;
    }
    eprintln!("[developer] Opening a link to {host} in the browser.");
    if let Err(error) = app.opener().open_url(url.as_str(), None::<&str>) {
        eprintln!("[developer] Could not open {host} in the browser: {error}");
    }
}
