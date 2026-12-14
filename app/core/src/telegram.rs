//! Telegram through TDLib, Telegram's own client library (the same one HowlGram uses).
use tdlib_rs::functions;

/// TDLib's version, read from the library itself: proves that it is linked and runs.
pub async fn library_version() -> Result<String, String> {
    // TDLib delivers every answer through receive(), which blocks, so a thread of its own reads it.
    std::thread::spawn(|| loop {
        tdlib_rs::receive();
    });
    let client_id = tdlib_rs::create_client();
    match functions::get_option("version".into(), client_id).await {
        Ok(tdlib_rs::enums::OptionValue::String(value)) => Ok(value.value),
        other => Err(format!("unexpected answer from TDLib: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn tdlib_answers_with_its_version() {
        assert!(super::library_version().await.unwrap().starts_with("1."));
    }
}
