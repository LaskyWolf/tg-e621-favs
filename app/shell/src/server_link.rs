//! The only file that knows how the program's HTTP server is started.
//!
//! Today it serves `web/dist` so the window shows the real page; the API is not there yet. When
//! `yiff_core::server::serve` exists, the body of `start_server` becomes one call to it (see the report: the
//! signature is `serve(listener, data_dir, web_dist, browsers)`), and `static_pages` is deleted.
use crate::browsers::Browsers;
use anyhow::Context;
use axum::{Router, response::Html, routing::get};
use std::{path::PathBuf, sync::Arc};
use tower_http::services::ServeDir;

/// Starts the server on a free local port and returns the port.
pub async fn start_server<B: Browsers>(
    _data_dir: PathBuf,
    web_dist: PathBuf,
    _browsers: Arc<B>,
) -> anyhow::Result<u16> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("no free local port")?;
    let port = listener.local_addr()?.port();
    let app = static_pages(&web_dist)?;
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            eprintln!("[developer] The local server stopped: {error}");
        }
    });
    Ok(port)
}

/// `web/dist` as it is, with the page's `__TOKEN__` replaced by a random one like the Python server did.
fn static_pages(web_dist: &std::path::Path) -> anyhow::Result<Router> {
    let index = web_dist.join("index.html");
    let page = std::fs::read_to_string(&index)
        .with_context(|| format!("The page is not built: {} is missing. Run `npm ci && npm run build` in web/.", index.display()))?;
    let page = Arc::new(page.replace("__TOKEN__", &random_token()?));
    let index = move || {
        let page = page.clone();
        async move { Html(page.as_str().to_owned()) }
    };
    Ok(Router::new()
        .route("/", get(index.clone()))
        .fallback_service(ServeDir::new(web_dist).append_index_html_on_directories(false).fallback(get(index))))
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random numbers: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn get_text(port: u16, path: &str) -> String {
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        socket.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        let mut text = String::new();
        socket.read_to_string(&mut text).await.unwrap();
        text
    }

    struct NoBrowsers;
    impl Browsers for NoBrowsers {
        async fn fa_sign_in(&self) -> anyhow::Result<crate::fa::Cookies> {
            unreachable!()
        }
        async fn fa_favorite(&self, _post: u64, _favorite: bool) -> anyhow::Result<crate::fa::Outcome> {
            unreachable!()
        }
        async fn x_sign_in(&self) -> anyhow::Result<()> {
            unreachable!()
        }
        async fn x_likes(&self, _tweets: tokio::sync::mpsc::Sender<Vec<String>>) -> anyhow::Result<()> {
            unreachable!()
        }
        async fn x_like(&self, _tweet_url: &str) -> anyhow::Result<crate::x::LikeOutcome> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn serves_the_page_with_a_token_and_falls_back_to_it() {
        let dist = std::env::temp_dir().join(format!("yiff-shell-dist-{}", std::process::id()));
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(dist.join("index.html"), r#"<meta name="token" content="__TOKEN__">"#).unwrap();
        std::fs::write(dist.join("a.js"), "console.log(1)").unwrap();
        let port = start_server(PathBuf::new(), dist.clone(), Arc::new(NoBrowsers)).await.unwrap();
        let home = get_text(port, "/").await;
        assert!(home.contains(r#"content=""#) && !home.contains("__TOKEN__"));
        assert!(get_text(port, "/a.js").await.contains("console.log(1)"));
        assert!(get_text(port, "/searches/deep/link").await.contains(r#"name="token""#));
        std::fs::remove_dir_all(&dist).unwrap();
    }

    #[tokio::test]
    async fn explains_a_missing_build() {
        let error = start_server(PathBuf::new(), PathBuf::from("/nonexistent-dist"), Arc::new(NoBrowsers)).await.unwrap_err();
        assert!(error.to_string().contains("npm run build"));
    }
}
