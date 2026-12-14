//! A window that stays on one site (no pop-ups, downloads or navigation elsewhere) and hears what its page reports.
use crate::urls::site_page;
use anyhow::{Context, bail};
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf, sync::Mutex, time::Duration};
use tauri::{
    AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, webview::NewWindowResponse,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use url::Url;

/// One channel per open window, by label, filled by `page_state`.
#[derive(Default)]
pub struct Reports(Mutex<HashMap<String, UnboundedSender<Value>>>);

/// Called by the page scripts in scripts/. The capability in capabilities/ limits it to the two login windows.
#[tauri::command]
pub fn page_state(window: WebviewWindow, reports: State<Reports>, state: Value) {
    let Ok(channels) = reports.0.lock() else { return };
    if let Some(channel) = channels.get(window.label()) {
        // A closed channel means the window's task already finished; nobody wants the report.
        let _ = channel.send(state);
    }
}

pub struct Locked<'a> {
    pub label: &'static str,
    pub title: &'static str,
    pub busy: &'static str,
    pub hosts: &'static [&'static str],
    pub profile: PathBuf,
    pub script: &'static str,
    pub start: &'a str,
}

/// An open window; dropping it closes the window.
pub struct Session {
    app: AppHandle,
    pub window: WebviewWindow,
    reports: UnboundedReceiver<Value>,
}

impl Locked<'_> {
    pub fn open(&self, app: &AppHandle) -> anyhow::Result<Session> {
        if app.get_webview_window(self.label).is_some() {
            bail!("{}", self.busy);
        }
        std::fs::create_dir_all(&self.profile).with_context(|| format!("cannot create {}", self.profile.display()))?;
        let (sender, reports) = unbounded_channel();
        app.state::<Reports>().0.lock().map_err(|_| anyhow::anyhow!("report list is broken"))?.insert(self.label.into(), sender);
        let hosts = self.hosts;
        let window = WebviewWindowBuilder::new(app, self.label, WebviewUrl::External(Url::parse(self.start)?))
            .title(self.title)
            .inner_size(960.0, 740.0)
            .data_directory(self.profile.clone())
            .initialization_script(self.script)
            // Sites list the cameras at login; inside Flatpak that alone pops up the system's camera dialog.
            .initialization_script_for_all_frames("delete Navigator.prototype.mediaDevices;")
            .on_navigation(move |url| site_page(url, hosts))
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build()?;
        Ok(Session { app: app.clone(), window, reports })
    }
}

impl Session {
    /// The next report from the page, or None after half a second without one. Fails once the window is closed.
    pub async fn next(&mut self) -> anyhow::Result<Option<Value>> {
        if self.app.get_webview_window(self.window.label()).is_none() {
            bail!("The window was closed before it finished.");
        }
        Ok(tokio::time::timeout(Duration::from_millis(500), self.reports.recv()).await.ok().flatten())
    }

    pub fn is_open(&self) -> bool {
        self.app.get_webview_window(self.window.label()).is_some()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(mut channels) = self.app.state::<Reports>().0.lock() {
            channels.remove(self.window.label());
        }
        // The window may already be gone (the person closed it); then there is nothing to close.
        let _ = self.window.close();
    }
}

/// Waits until `has_cookie` holds for the cookies of `site`, polling once a second.
pub async fn wait_for_cookies<T>(
    session: &Session,
    site: &str,
    mut found: impl FnMut(&[tauri::webview::Cookie<'static>]) -> Option<T>,
) -> anyhow::Result<T> {
    let site = Url::parse(site)?;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if !session.is_open() {
            bail!("The window closed before you signed in.");
        }
        let cookies = session.window.cookies_for_url(site.clone()).context("cannot read the window's cookies")?;
        if let Some(done) = found(&cookies) {
            return Ok(done);
        }
    }
}
