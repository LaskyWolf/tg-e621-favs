//! What goes wrong when talking to Telegram, as sentences a person can act on.

/// Longest wait, in seconds, that a request sleeps through by itself (Telethon's `flood_sleep_threshold`).
pub(super) const FLOOD_LIMIT: u64 = 3600;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// TDLib's own `error` object. `message` is Telegram's code ("PHONE_CODE_INVALID"); Display gives the sentence.
    #[error("{}", friendly_error(.message))]
    Telegram { code: i32, message: String },
    /// Anything that did not come from Telegram's servers: a stopped library, a timeout, a missing file.
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub(super) fn other(text: impl Into<String>) -> Self {
        Error::Other(text.into())
    }

    /// The Telegram code ("CHAT_ADMIN_REQUIRED") when Telegram refused; None for `Other`.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::Telegram { message, .. } => Some(message),
            Error::Other(_) => None,
        }
    }
}

/// Seconds Telegram asks to wait: "FLOOD_WAIT_60" and "Too Many Requests: retry after 60" both give 60.
pub(super) fn retry_after(message: &str) -> Option<u64> {
    let tail = message.strip_prefix("FLOOD_WAIT_").or_else(|| message.split("retry after ").nth(1))?;
    tail.trim().parse().ok()
}

/// Telegram's error codes as a short sentence. Unknown codes keep their code, so they can still be searched.
pub fn friendly_error(message: &str) -> String {
    if let Some(seconds) = retry_after(message) {
        return format!("Telegram asks you to wait {seconds} seconds, then try again.");
    }
    match message {
        "PHONE_NUMBER_INVALID" => "Telegram does not accept this phone number. Include the country code, like +39.".into(),
        "PHONE_NUMBER_BANNED" => "Telegram has banned this phone number.".into(),
        "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => "Telegram refused the api_id and api_hash. Check them at my.telegram.org.".into(),
        "PHONE_CODE_INVALID" | "PHONE_CODE_EMPTY" => "That code is wrong. Check the Telegram app and try again.".into(),
        "PHONE_CODE_EXPIRED" => "That code expired. Ask for a new one.".into(),
        "PASSWORD_HASH_INVALID" => "That password is wrong.".into(),
        "Wrong database encryption key" | "Failed to open database" => {
            "The saved Telegram login cannot be opened. Delete the telegram folder in the data folder and log in again.".into()
        }
        "CHAT_ADMIN_REQUIRED" | "MESSAGE_DELETE_FORBIDDEN" => "Telegram does not let you delete this message.".into(),
        "Chat not found" | "CHAT_ID_INVALID" | "PEER_ID_INVALID" => "That chat is not among your chats.".into(),
        _ if message.starts_with("Call to ") && message.ends_with("unexpected") => "Telegram is not waiting for that step now.".into(),
        _ => format!("Telegram says: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes_become_sentences_and_unknown_ones_keep_their_code() {
        assert!(friendly_error("PHONE_NUMBER_INVALID").contains("country code"));
        assert_eq!(friendly_error("PASSWORD_HASH_INVALID"), "That password is wrong.");
        assert_eq!(friendly_error("SOMETHING_NEW"), "Telegram says: SOMETHING_NEW");
        let error = Error::Telegram { code: 400, message: "PHONE_CODE_EXPIRED".into() };
        assert_eq!(error.to_string(), "That code expired. Ask for a new one.");
        assert_eq!(error.code(), Some("PHONE_CODE_EXPIRED"));
    }

    #[test]
    fn both_forms_of_a_flood_wait_give_the_seconds() {
        assert_eq!(retry_after("FLOOD_WAIT_60"), Some(60));
        assert_eq!(retry_after("Too Many Requests: retry after 17"), Some(17));
        assert_eq!(retry_after("PHONE_CODE_INVALID"), None);
        assert!(friendly_error("Too Many Requests: retry after 17").contains("17 seconds"));
    }
}
