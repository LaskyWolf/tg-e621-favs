//! Looks for a newer GitHub release. Windows downloads and runs the installer; other systems open the release page.
use anyhow::{Context, bail};
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const REPO: &str = "LaskyWolf/yiff-em-all";
pub const LATEST: &str = "https://api.github.com/repos/LaskyWolf/yiff-em-all/releases/latest";
/// The release's installer asset; the release workflow gives the NSIS installer this name.
pub const INSTALLER: &str = "TelegramLikeBot-Setup.exe";

#[derive(Debug, PartialEq)]
pub struct Update {
    pub version: String,
    pub page: String,
    pub installer: Option<Installer>,
}

#[derive(Debug, PartialEq)]
pub struct Installer {
    pub url: String,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    browser_download_url: Option<String>,
}

fn parts(version: &str) -> Option<[u64; 3]> {
    let mut numbers = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut next = || numbers.next().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?.parse().ok();
    let found = [next()?, next()?, next()?];
    numbers.next().is_none().then_some(found)
}

/// Whether `latest` is a higher MAJOR.MINOR.PATCH than `current`; a leading "v" is ignored, anything else is not newer.
pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parts(latest), parts(current)), (Some(a), Some(b)) if a > b)
}

/// The newer release described by GitHub's JSON, or None when `current` is the latest.
pub fn parse_release(json: &str, current: &str) -> anyhow::Result<Option<Update>> {
    let release: Release = serde_json::from_str(json).context("GitHub's answer is not a release")?;
    if !is_newer(&release.tag_name, current) {
        return Ok(None);
    }
    let asset = release.assets.iter().find(|asset| asset.name == INSTALLER);
    let sha256 = asset
        .and_then(|asset| asset.digest.as_deref())
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let url = asset
        .and_then(|asset| asset.browser_download_url.as_deref())
        .filter(|url| url.starts_with(&format!("https://github.com/{REPO}/releases/download/")));
    Ok(Some(Update {
        version: release.tag_name.trim_start_matches('v').to_string(),
        page: format!("https://github.com/{REPO}/releases/tag/{}", release.tag_name),
        installer: url.zip(sha256).map(|(url, sha256)| Installer { url: url.into(), sha256: sha256.into() }),
    }))
}

pub async fn find_update(current: &str) -> anyhow::Result<Option<Update>> {
    let response = reqwest::Client::new()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "yiff-em-all")
        .send()
        .await?;
    if !response.status().is_success() {
        bail!("GitHub answered {}", response.status().as_u16());
    }
    parse_release(&response.text().await?, current)
}

/// Downloads the installer into `folder` and returns its path; the file only gets its name once its SHA-256 matches.
pub async fn download(installer: &Installer, folder: &Path) -> anyhow::Result<PathBuf> {
    let response = reqwest::get(&installer.url).await?;
    if !response.status().is_success() {
        bail!("The download failed ({}).", response.status().as_u16());
    }
    let part = folder.join(format!("{INSTALLER}.part"));
    let outcome = write_checked(response, &part, &installer.sha256).await;
    if let Err(error) = outcome {
        let _ = tokio::fs::remove_file(&part).await; // best effort: the error below is what matters
        return Err(error);
    }
    let done = folder.join(INSTALLER);
    tokio::fs::rename(&part, &done).await?;
    Ok(done)
}

async fn write_checked(response: reqwest::Response, part: &Path, sha256: &str) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::create(part).await?;
    let mut hash = Sha256::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        hash.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    if format!("{:x}", hash.finalize()) != sha256 {
        bail!("The downloaded installer does not match the release's checksum, so it was not run.");
    }
    Ok(())
}

/// Asks once at start whether a newer release exists, and offers it. `TLB_NO_UPDATE_CHECK=1` turns it off, and
/// unpackaged (debug) runs never ask.
pub async fn offer(app: tauri::AppHandle) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    use tauri_plugin_opener::OpenerExt;
    if cfg!(debug_assertions) || std::env::var_os("TLB_NO_UPDATE_CHECK").is_some() {
        return;
    }
    let outcome: anyhow::Result<()> = async {
        let Some(update) = find_update(&app.package_info().version.to_string()).await? else { return Ok(()) };
        let installer = update.installer.as_ref().filter(|_| cfg!(windows));
        let (yes, detail) = match installer {
            Some(_) => ("Update now", "It downloads, then the app restarts to install it. Your data stays."),
            None => ("Open the download page", "Download the new file there and install it over this one. Your data stays."),
        };
        let asked = app.clone();
        let version = update.version.clone();
        let accepted = tokio::task::spawn_blocking(move || {
            asked
                .dialog()
                .message(format!("Yiff 'Em All {version} is available.\n\n{detail}"))
                .title("Update available")
                .kind(MessageDialogKind::Info)
                .buttons(MessageDialogButtons::OkCancelCustom(yes.into(), "Later".into()))
                .blocking_show()
        })
        .await?;
        if !accepted {
            return Ok(());
        }
        let Some(installer) = installer else {
            app.opener().open_url(&update.page, None::<&str>)?;
            return Ok(());
        };
        let path = download(installer, &std::env::temp_dir()).await?;
        std::process::Command::new(path).spawn()?;
        app.exit(0);
        Ok(())
    }
    .await;
    if let Err(error) = outcome {
        eprintln!("[developer] Update check failed: {error}");
        if error.to_string().contains("checksum") || error.to_string().contains("download") {
            app.dialog().message(error.to_string()).title("Update failed").kind(MessageDialogKind::Error).show(|_| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn release(tag: &str, asset: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","assets":[{asset}]}}"#)
    }

    fn good_asset() -> String {
        format!(
            r#"{{"name":"{INSTALLER}","digest":"sha256:{DIGEST}","browser_download_url":"https://github.com/{REPO}/releases/download/x/{INSTALLER}"}}"#
        )
    }

    #[test]
    fn compares_versions_by_number_not_text() {
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(!is_newer("v1.2.0", "1.2.0"));
        assert!(!is_newer("v1.1.9", "1.2.0"));
        assert!(!is_newer("nightly", "1.2.0"));
        assert!(!is_newer("v1.2.0.1", "1.2.0"));
        assert!(!is_newer("v1.2", "1.1.0"));
    }

    #[test]
    fn offers_a_newer_release_with_its_checksummed_installer() {
        let update = parse_release(&release("v1.3.0", &good_asset()), "1.2.0").unwrap().unwrap();
        assert_eq!(update.version, "1.3.0");
        assert_eq!(update.page, format!("https://github.com/{REPO}/releases/tag/v1.3.0"));
        assert_eq!(update.installer.unwrap().sha256, DIGEST);
        assert!(parse_release(&release("v1.3.0", &good_asset()), "1.3.0").unwrap().is_none());
    }

    #[test]
    fn offers_no_installer_without_checksum_or_from_another_address() {
        let no_digest = good_asset().replace(&format!(r#""digest":"sha256:{DIGEST}","#), "");
        assert!(parse_release(&release("v1.3.0", &no_digest), "1.2.0").unwrap().unwrap().installer.is_none());
        let evil = good_asset().replace("https://github.com", "https://evil.example");
        assert!(parse_release(&release("v1.3.0", &evil), "1.2.0").unwrap().unwrap().installer.is_none());
        let other_name = good_asset().replace(INSTALLER, "TelegramLikeBot.AppImage");
        assert!(parse_release(&release("v1.3.0", &other_name), "1.2.0").unwrap().unwrap().installer.is_none());
    }

    #[test]
    fn rejects_json_that_is_not_a_release() {
        assert!(parse_release(r#"{"message":"rate limited"}"#, "1.0.0").is_err());
    }

    #[tokio::test]
    async fn keeps_a_download_only_when_its_checksum_matches() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/i", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\ninstaller").await.unwrap();
            }
        });
        let folder = std::env::temp_dir().join(format!("yiff-shell-update-{}", std::process::id()));
        tokio::fs::create_dir_all(&folder).await.unwrap();
        let good = format!("{:x}", Sha256::digest(b"installer"));
        let path = download(&Installer { url: url.clone(), sha256: good }, &folder).await.unwrap();
        assert_eq!(tokio::fs::read(&path).await.unwrap(), b"installer");
        tokio::fs::remove_file(&path).await.unwrap();
        let bad = download(&Installer { url, sha256: DIGEST.into() }, &folder).await;
        assert!(bad.unwrap_err().to_string().contains("checksum"));
        let mut left = tokio::fs::read_dir(&folder).await.unwrap();
        assert!(left.next_entry().await.unwrap().is_none());
        tokio::fs::remove_dir(&folder).await.unwrap();
    }
}
