//! Opening TDLib: its parameters, its database key and the wait for the first login state.

use super::transport::{Tdlib, Transport};
use super::*;

pub(super) type Parts = (Arc<dyn Transport>, watch::Receiver<Status>, tokio::task::JoinHandle<()>);

/// Opens TDLib, gives it its parameters and waits for the login state.
pub(super) async fn connect(settings: &Settings, connector: &Connector) -> Result<Parts> {
    let transport = connector()?;
    let (status, watching) = watch::channel(Status::new());
    let status = Arc::new(status);
    let mut updates = transport.updates(); // before the first request
    let watcher = {
        let status = status.clone();
        tokio::spawn(async move {
            loop {
                match updates.recv().await {
                    Ok(update) => status.send_modify(|status| status.apply(&update)),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    };
    let ready = async {
        let state = transport.send(json!({"@type": "getAuthorizationState"})).await?;
        // The answer may be older than an update that already arrived: it only fills in what nothing told yet.
        status.send_if_modified(|status| {
            if status.login != LoginState::Starting {
                return false;
            }
            status.login = LoginState::from_json(&state);
            status.login != LoginState::Starting
        });
        if state["@type"] == "authorizationStateWaitTdlibParameters" {
            transport.send(parameters(settings)).await?;
        }
        wait_for(&watching, LOGIN_WAIT, |status| status.login != LoginState::Starting).await
    };
    match ready.await {
        Ok(_) => Ok((transport, watching, watcher)),
        Err(error) => {
            watcher.abort();
            transport.shutdown().await;
            Err(error)
        }
    }
}

fn parameters(settings: &Settings) -> Value {
    json!({"@type": "setTdlibParameters", "use_test_dc": false, "database_directory": settings.directory, "files_directory": "",
           "database_encryption_key": settings.key, "use_file_database": false, "use_chat_info_database": true,
           "use_message_database": false, "use_secret_chats": false, "api_id": settings.api_id, "api_hash": settings.api_hash,
           "system_language_code": "en", "device_model": "Desktop", "system_version": "", "application_version": env!("CARGO_PKG_VERSION")})
}

pub(super) async fn wait_for(status: &watch::Receiver<Status>, within: Duration, done: impl Fn(&Status) -> bool) -> Result<Status> {
    let mut status = status.clone();
    match timeout(within, status.wait_for(|status| done(status))).await {
        Ok(Ok(found)) => Ok(found.clone()),
        Ok(Err(_)) => Err(Error::other("Telegram's library stopped.")),
        Err(_) => Err(Error::other("Telegram did not answer in time. Check the connection and try again.")),
    }
}

/// Creates the database folder (private to this user) and reads or makes the database key.
pub(super) fn prepare(directory: &Path, key_file: &Path) -> std::io::Result<String> {
    use std::io::Write;
    std::fs::create_dir_all(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
    }
    match std::fs::read_to_string(key_file) {
        Ok(key) if !key.trim().is_empty() => return Ok(key.trim().to_string()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    // Hexadecimal digits are valid base64, which is how TDLib reads its key.
    let key: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(key_file)?.write_all(key.as_bytes())?;
    Ok(key)
}

/// TDLib's version, read from the library itself: proves that it is linked and runs.
pub async fn library_version() -> std::result::Result<String, String> {
    let tdlib = Tdlib::open(&std::env::temp_dir().join("tdlib-version-check.log"));
    let mut updates = tdlib.updates();
    let answer = tdlib.send(json!({"@type": "getOption", "name": "version"})).await;
    // A client left open makes TDLib abort the process when it exits.
    let _ = tdlib.send(json!({"@type": "close"})).await;
    let closed = async {
        while let Ok(update) = updates.recv().await {
            if update["authorization_state"]["@type"] == "authorizationStateClosed" {
                break;
            }
        }
    };
    let _ = timeout(CLOSE_WAIT, closed).await;
    tdlib.shutdown().await;
    match answer {
        Ok(value) if value["@type"] == "optionValueString" => Ok(value["value"].as_str().unwrap_or_default().to_string()),
        other => Err(format!("unexpected answer from TDLib: {other:?}")),
    }
}
