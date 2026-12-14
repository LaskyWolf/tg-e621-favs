//! The only file that knows how the program's HTTP server is started: the core's server, on a free local port.
use anyhow::Context;
use std::{path::PathBuf, sync::Arc};
use yiff_core::server::{Browsers, serve};

/// The running server. `stop` closes it and Telegram; quit only after it returns.
#[derive(Debug)]
pub struct Server {
    pub port: u16,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    pub async fn stop(self) {
        let _ = self.stop.send(()); // the server already ended: nothing to stop
        if let Err(error) = self.task.await {
            eprintln!("[developer] The local server did not stop cleanly: {error}");
        }
    }
}

/// Starts the server on a free local port. Refuses at once when the page is not built, so the window says how to
/// build it instead of showing an error page.
pub async fn start_server<B: Browsers>(data_dir: PathBuf, web_dist: PathBuf, browsers: Arc<B>) -> anyhow::Result<Server> {
    let index = web_dist.join("index.html");
    anyhow::ensure!(index.exists(), "The page is not built: {} is missing. Run `npm ci && npm run build` in web/.", index.display());
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("no free local port")?;
    let port = listener.local_addr()?.port();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let stopped = async {
            let _ = stopped.await; // a dropped sender also means stop
        };
        if let Err(error) = serve(listener, data_dir, web_dist, browsers, stopped).await {
            eprintln!("[developer] The local server stopped: {error:#}");
        }
    });
    Ok(Server { port, stop, task })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use yiff_core::furaffinity::Cookies;
    use yiff_core::likes::LikeOutcome;
    use yiff_core::types::MatchState;

    async fn get_text(port: u16, path: &str) -> String {
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut text = String::new();
        socket.read_to_string(&mut text).await.unwrap();
        text
    }

    struct NoBrowsers;
    impl Browsers for NoBrowsers {
        async fn fa_sign_in(&self) -> anyhow::Result<Cookies> {
            anyhow::bail!("no window in tests")
        }
        async fn fa_favorite(&self, _post: u64, _favorite: bool) -> anyhow::Result<MatchState> {
            anyhow::bail!("no window in tests")
        }
        async fn x_sign_in(&self) -> anyhow::Result<()> {
            anyhow::bail!("no window in tests")
        }
        async fn x_like(&self, _tweet_url: &str, _like: bool) -> anyhow::Result<LikeOutcome> {
            anyhow::bail!("no window in tests")
        }
        async fn x_likes(&self, _tweets: tokio::sync::mpsc::Sender<Vec<String>>) -> anyhow::Result<()> {
            anyhow::bail!("no window in tests")
        }
    }

    #[tokio::test]
    async fn serves_the_page_with_a_token_and_the_welcome_screen() {
        let dist = tempfile_dir("dist");
        let data = tempfile_dir("data");
        std::fs::write(dist.join("index.html"), r#"<meta name="token" content="__TOKEN__">"#).unwrap();
        std::fs::create_dir_all(dist.join("assets")).unwrap();
        std::fs::write(dist.join("assets").join("a.js"), "console.log(1)").unwrap();
        let server = start_server(data.clone(), dist.clone(), Arc::new(NoBrowsers)).await.unwrap();
        let port = server.port;
        let home = get_text(port, "/").await;
        assert!(home.contains(r#"content=""#) && !home.contains("__TOKEN__"), "{home}");
        assert!(get_text(port, "/assets/a.js").await.contains("console.log(1)"));
        assert!(get_text(port, "/api/hub").await.contains(r#""step":"keys""#));
        tokio::time::timeout(std::time::Duration::from_secs(10), server.stop()).await.expect("stop returns");
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "the port is closed after stop");
        for dir in [dist, data] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn tempfile_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yiff-shell-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn explains_a_missing_build() {
        let error = start_server(PathBuf::new(), PathBuf::from("/nonexistent-dist"), Arc::new(NoBrowsers)).await.unwrap_err();
        assert!(error.to_string().contains("npm run build"));
    }
}
