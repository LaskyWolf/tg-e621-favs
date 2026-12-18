//! config.json (the keys, the chosen chats, the delete flags), the checks on what the welcome screen sends, and the
//! desktop's colors for the page.
//!
//! The settings are kept as a JSON object, not a struct, so keys this version does not know (an older or newer
//! program's) survive a save.
use crate::outcomes::AutoRule;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The keys without which the program cannot start.
pub const REQUIRED: [&str; 4] = ["telegram_api_id", "telegram_api_hash", "e621_username", "e621_api_key"];

/// A refusal the person can act on; the message is shown on the welcome screen as it is.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn refused(text: impl Into<String>) -> SettingsError {
    SettingsError::Refused(text.into())
}

/// A chat in the list of chosen chats: Saved Messages has the id "me", every other chat its Telegram number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub id: ChatId,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChatId {
    Peer(i64),
    Me(String),
}

impl Chat {
    pub fn saved() -> Self {
        Self { id: ChatId::Me("me".into()), name: "Saved Messages".into(), kind: "saved".into() }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings(Map<String, Value>);

/// The accounts' keys, checked to be filled in. See [`Settings::set_keys`].
#[derive(Debug, Clone, PartialEq)]
pub struct Keys {
    pub api_id: i64,
    pub api_hash: String,
    pub e621_user: String,
    pub e621_key: String,
}

impl Keys {
    /// The keys without surrounding spaces. Refused when the api_id isn't a number or a field is empty.
    pub fn new(api_id: &str, api_hash: &str, e621_user: &str, e621_key: &str) -> Result<Self, SettingsError> {
        let api_id = api_id.trim();
        let api_id = api_id
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| api_id.parse().ok())
            .flatten()
            .ok_or_else(|| refused("The Telegram api_id is a number, like 1234567."))?;
        let [api_hash, e621_user, e621_key] = [api_hash, e621_user, e621_key].map(|field| field.trim().to_string());
        if [&api_hash, &e621_user, &e621_key].iter().any(|field| field.is_empty()) {
            return Err(refused("Fill in every field."));
        }
        Ok(Self { api_id, api_hash, e621_user, e621_key })
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
    }
}

impl Settings {
    /// Reads config.json; a missing file is empty settings, a damaged one is refused.
    pub fn read(path: &Path) -> Result<Self, SettingsError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.into()),
        };
        // Notepad may start the file with a BOM.
        match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
            Ok(Value::Object(map)) => Ok(Self(map)),
            Ok(_) => Err(refused("config.json is not valid JSON: it should hold one object.")),
            Err(error) => Err(refused(format!("config.json is not valid JSON: {error}"))),
        }
    }

    /// Writes config.json whole or not at all, readable by this user only: it holds the keys.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(&self.0).map_err(std::io::Error::from)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&temporary, path)?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.0.get(key)?.as_str()
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.into(), value.into());
    }

    pub fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }

    pub fn has_keys(&self) -> bool {
        REQUIRED.iter().all(|key| truthy(self.get(key)))
    }

    /// Keeps the checked keys. An empty SauceNAO key, the optional one, turns SauceNAO off. Returns whether the
    /// Telegram api_id or api_hash changed, so the Telegram connection must be made again.
    pub fn set_keys(&mut self, keys: &Keys, saucenao_key: &str) -> bool {
        let changed = self.get("telegram_api_id").and_then(Value::as_i64) != Some(keys.api_id)
            || self.get_str("telegram_api_hash") != Some(&keys.api_hash);
        self.set("telegram_api_id", keys.api_id);
        self.set("telegram_api_hash", keys.api_hash.as_str());
        self.set("e621_username", keys.e621_user.as_str());
        self.set("e621_api_key", keys.e621_key.as_str());
        self.set("saucenao_api_key", saucenao_key.trim());
        changed
    }

    pub fn e621_user(&self) -> Option<&str> {
        self.get_str("e621_username")
    }

    pub fn bluesky_handle(&self) -> Option<&str> {
        self.get_str("bluesky_handle").filter(|handle| !handle.is_empty())
    }

    /// Keeps a Bluesky login, or forgets it with None. See [`bluesky_login`].
    pub fn set_bluesky(&mut self, login: Option<&(String, String)>) {
        let (handle, password) = login.map_or(("", ""), |(handle, password)| (handle, password));
        self.set("bluesky_handle", handle);
        self.set("bluesky_app_password", password);
    }

    /// Whether Start check also reads your Bluesky and X likes, each liked post becoming a card. Off until you turn
    /// it on: the program is first there to empty Telegram.
    pub fn import_likes(&self) -> bool {
        truthy(self.get("import_likes"))
    }

    pub fn delete_after(&self) -> bool {
        truthy(self.get("delete_after_favorite"))
    }

    /// Whether skipped messages are deleted too; follows `delete_after` until the person has chosen.
    pub fn delete_skipped(&self) -> bool {
        truthy(self.get("delete_after_skip").or_else(|| self.get("delete_after_favorite")))
    }

    pub fn chats(&self) -> Result<Vec<Chat>, SettingsError> {
        match self.get("chats") {
            None => Ok(vec![]),
            Some(chats) => serde_json::from_value(chats.clone())
                .map_err(|error| refused(format!("The chats in config.json are not valid: {error}"))),
        }
    }

    pub fn active_chat(&self) -> Option<ChatId> {
        serde_json::from_value(self.get("active_chat")?.clone()).ok()
    }

    pub fn set_active_chat(&mut self, id: &ChatId) {
        self.0.insert("active_chat".into(), serde_json::to_value(id).unwrap_or(Value::Null));
    }

    /// The chat to open at start: the last active one while it is still chosen, otherwise the first chosen.
    pub fn startup_chat(&self) -> Result<Option<ChatId>, SettingsError> {
        let chats = self.chats()?;
        let wanted = self.active_chat().filter(|wanted| chats.iter().any(|chat| &chat.id == wanted));
        Ok(wanted.or_else(|| chats.first().map(|chat| chat.id.clone())))
    }

    /// Keeps these of the `available` chats as the ones to check, and the delete flags. Skipped messages are only
    /// deleted along with favorites, so `delete_skipped` needs `delete_after`. Returns the flags as kept.
    /// Refused, with nothing changed, when none of `ids` is available.
    pub fn choose_chats(
        &mut self,
        available: &[Chat],
        ids: &[ChatId],
        delete_after: bool,
        delete_skipped: bool,
    ) -> Result<(bool, bool), SettingsError> {
        let chosen: Vec<&Chat> = ids.iter().filter_map(|id| available.iter().find(|chat| &chat.id == id)).collect();
        if chosen.is_empty() {
            return Err(refused("Pick at least one chat."));
        }
        let delete_skipped = delete_after && delete_skipped;
        self.set("chats", serde_json::to_value(&chosen).map_err(std::io::Error::from)?);
        self.set("delete_after_favorite", delete_after);
        self.set("delete_after_skip", delete_skipped);
        Ok((delete_after, delete_skipped))
    }

    /// Forgets the chats and the active one, as logging out of Telegram does.
    pub fn forget_chats(&mut self) {
        self.remove("chats");
        self.remove("active_chat");
    }

    /// The saved automatic-favorite rule, or None when there is none or it is out of range (it is then ignored
    /// and the terminal says why).
    pub fn auto_rule(&self) -> Option<AutoRule> {
        match AutoRule::from_json(self.get("auto_rule")?) {
            Ok(rule) => Some(rule),
            Err(error) => {
                eprintln!("The saved automatic-favorite rule is ignored: {error}");
                None
            }
        }
    }

    pub fn set_auto_rule(&mut self, rule: &AutoRule) {
        self.0.insert("auto_rule".into(), serde_json::to_value(rule).unwrap_or(Value::Null));
    }
}

/// (handle, app password) of a Bluesky login, the handle without its @; None when either is empty, which
/// disconnects.
pub fn bluesky_login(handle: &str, password: &str) -> Option<(String, String)> {
    let (handle, password) = (handle.trim().trim_start_matches('@'), password.trim());
    (!handle.is_empty() && !password.is_empty()).then(|| (handle.to_string(), password.to_string()))
}

/// Asks e621 whether it accepts the username and API key. `base_url` is e621's address (no trailing slash).
pub async fn check_e621(http: &reqwest::Client, base_url: &str, user: &str, key: &str) -> Result<(), SettingsError> {
    let response = http
        .get(format!("{base_url}/favorites.json"))
        .query(&[("limit", "1")])
        .basic_auth(user, Some(key))
        .header(reqwest::header::USER_AGENT, format!("tg-e621-favs/1.0 (by {user} on e621)"))
        .send()
        .await
        .map_err(|error| {
            let kind = if error.is_timeout() {
                "TimeoutException"
            } else if error.is_connect() {
                "ConnectError"
            } else {
                "TransportError"
            };
            refused(format!("e621 did not answer ({kind}). Check the connection and try again."))
        })?;
    match response.status().as_u16() {
        401 | 403 => Err(refused(
            "e621 refused this username and API key. The key is on e621: Account > Manage API Access.",
        )),
        status if status >= 400 => Err(refused(format!("e621 answered with an error ({status}). Try again in a moment."))),
        _ => Ok(()),
    }
}

/// The JSON object of a request from the page. Its requests come from a browser, so every value is checked: the
/// error is the text of a 400 Bad Request.
pub fn parse_body(body: &[u8]) -> Result<Map<String, Value>, &'static str> {
    match serde_json::from_slice(body) {
        Ok(Value::Object(data)) => Ok(data),
        Ok(_) => Err("Send a JSON object."),
        Err(_) => Err("Send JSON."),
    }
}

/// Whether a JSON value is a whole number (the page's integers; true and false are not).
pub fn is_whole(value: &Value) -> bool {
    value.is_i64() || value.is_u64()
}

// The page's rail and toolbar take these colors from the KDE color scheme: (CSS variable, section, key, opacity).
const KDE_COLORS: [(&str, &str, &str, &str); 10] = [
    ("--chrome-bg", "Colors:Window", "BackgroundNormal", "1"),
    ("--chrome-toolbar", "Colors:Header", "BackgroundNormal", "1"),
    ("--chrome-text", "Colors:Window", "ForegroundNormal", "1"),
    ("--chrome-muted", "Colors:Window", "ForegroundInactive", "1"),
    ("--chrome-line", "Colors:Window", "ForegroundInactive", "0.2"),
    ("--chrome-hover", "Colors:Selection", "BackgroundNormal", "0.25"),
    ("--chrome-select", "Colors:Selection", "BackgroundNormal", "1"),
    ("--chrome-select-text", "Colors:Selection", "ForegroundNormal", "1"),
    ("--chrome-control", "Colors:Button", "BackgroundNormal", "1"),
    ("--chrome-control-line", "Colors:Button", "ForegroundInactive", "0.35"),
];

/// A CSS color from a KDE "red,green,blue" value; None when the value is not one.
fn rgba(value: &str, opacity: &str) -> Option<String> {
    let parts: Vec<&str> = value.split(',').take(3).map(str::trim).collect();
    let digits = |part: &&str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (parts.len() == 3 && parts.iter().all(digits)).then(|| format!("rgba({},{opacity})", parts.join(",")))
}

/// section → key (lower case) → value of an INI file such as kdeglobals. A line that is neither is ignored.
fn ini(text: &str) -> std::collections::HashMap<String, std::collections::HashMap<String, String>> {
    let mut sections: std::collections::HashMap<_, std::collections::HashMap<_, _>> = Default::default();
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            sections.entry(name.to_string()).or_default();
            current = Some(name.to_string());
        } else if let (Some(section), Some(at)) = (&current, line.find(['=', ':'])) {
            let (key, value) = (line[..at].trim().to_lowercase(), line[at + 1..].trim().to_string());
            sections.entry(section.clone()).or_default().insert(key, value);
        }
    }
    sections
}

/// CSS variables from the KDE color scheme in `path`; empty outside KDE or when it can't be read.
pub fn kde_colors(path: &Path) -> Map<String, Value> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Map::new(),
        Err(error) => {
            eprintln!("KDE colors not read, using the default look: {error}");
            return Map::new();
        }
    };
    let scheme = ini(&text);
    let mut colors = Map::new();
    for (name, section, key, opacity) in KDE_COLORS {
        // older schemes have no header colors
        let section = if section == "Colors:Header" && !scheme.contains_key(section) { "Colors:Window" } else { section };
        let value = scheme.get(section).and_then(|keys| keys.get(&key.to_lowercase()));
        if let Some(color) = value.and_then(|value| rgba(value, opacity)) {
            colors.insert(name.into(), color.into());
        }
    }
    colors
}

fn kdeglobals() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".config").join("kdeglobals"))
}

/// The desktop's colors for the page's rail and toolbar, as the object the page reads (CSS variable → color).
pub fn desktop_colors() -> Value {
    Value::Object(kdeglobals().map(|path| kde_colors(&path)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn keys() -> Keys {
        Keys::new("1234567", " hash ", "ann", "key").unwrap()
    }

    #[test]
    fn keys_are_trimmed_and_the_api_id_must_be_a_number() {
        assert_eq!(keys().api_hash, "hash");
        for (api_id, hash, expected) in [("abc", "h", "number"), ("", "h", "number"), ("1", " ", "Fill in")] {
            let error = Keys::new(api_id, hash, "ann", "key").unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn saving_keeps_unknown_keys_and_the_file_private() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("sub").join("config.json");
        let mut settings = Settings::default();
        settings.set("telegram_chat", "old");
        assert!(settings.set_keys(&keys(), ""));
        assert!(!settings.set_keys(&keys(), " sauce ")); // same Telegram keys: no new connection
        settings.save(&file).unwrap();
        let again = Settings::read(&file).unwrap();
        assert_eq!(again, settings);
        assert_eq!(again.get_str("saucenao_api_key"), Some("sauce"));
        assert_eq!(again.get_str("telegram_chat"), Some("old"));
        assert!(again.has_keys());
        assert!(!file.with_extension("tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_missing_config_is_empty_and_a_damaged_one_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.json");
        assert!(!Settings::read(&file).unwrap().has_keys());
        std::fs::write(&file, "\u{feff}{\"e621_username\": \"ann\"}").unwrap(); // Notepad's BOM
        assert_eq!(Settings::read(&file).unwrap().e621_user(), Some("ann"));
        std::fs::write(&file, "{nope").unwrap();
        assert!(Settings::read(&file).unwrap_err().to_string().starts_with("config.json is not valid JSON: "));
    }

    fn chat(id: i64) -> Chat {
        Chat { id: ChatId::Peer(id), name: format!("chat {id}"), kind: "group".into() }
    }

    #[test]
    fn chosen_chats_keep_their_order_and_skips_follow_favorites() {
        let available = [Chat::saved(), chat(5), chat(6)];
        let mut settings = Settings::default();
        let flags = settings.choose_chats(&available, &[ChatId::Peer(6), ChatId::Peer(9), ChatId::Me("me".into())], false, true);
        assert_eq!(flags.unwrap(), (false, false)); // skipped ones are only deleted along with favorites
        assert_eq!(settings.chats().unwrap(), [chat(6), Chat::saved()]);
        assert_eq!(settings.get("chats").unwrap()[1]["id"], "me");
        assert_eq!(settings.startup_chat().unwrap(), Some(ChatId::Peer(6)));
        settings.set_active_chat(&ChatId::Me("me".into()));
        assert_eq!(settings.startup_chat().unwrap(), Some(ChatId::Me("me".into())));
        settings.set_active_chat(&ChatId::Peer(77)); // no longer chosen
        assert_eq!(settings.startup_chat().unwrap(), Some(ChatId::Peer(6)));
        let error = settings.choose_chats(&available, &[ChatId::Peer(9)], true, true).unwrap_err();
        assert_eq!(error.to_string(), "Pick at least one chat.");
        assert_eq!(settings.chats().unwrap().len(), 2); // refused: nothing changed
        settings.forget_chats();
        assert_eq!((settings.chats().unwrap(), settings.startup_chat().unwrap()), (vec![], None));
    }

    #[test]
    fn delete_flags_default_to_the_favorites_one() {
        let mut settings = Settings::default();
        assert!((!settings.delete_after(), !settings.delete_skipped()) == (true, true));
        settings.set("delete_after_favorite", true);
        assert!(settings.delete_after() && settings.delete_skipped());
        settings.set("delete_after_skip", false);
        assert!(settings.delete_after() && !settings.delete_skipped());
    }

    #[test]
    fn a_saved_rule_out_of_range_is_ignored() {
        let mut settings = Settings::default();
        assert_eq!(settings.auto_rule(), None);
        let rule = AutoRule { score: 80, ..AutoRule::default() };
        settings.set_auto_rule(&rule);
        assert_eq!(settings.auto_rule(), Some(rule));
        settings.set("auto_rule", json!({"match": 3}));
        assert_eq!(settings.auto_rule(), None);
    }

    #[test]
    fn a_bluesky_login_needs_both_parts() {
        assert_eq!(bluesky_login(" @ann.bsky.social ", " pw "), Some(("ann.bsky.social".into(), "pw".into())));
        assert_eq!(bluesky_login("ann", ""), None);
        assert_eq!(bluesky_login("@", "pw"), None);
        let mut settings = Settings::default();
        settings.set_bluesky(bluesky_login("ann", "pw").as_ref());
        assert_eq!(settings.bluesky_handle(), Some("ann"));
        settings.set_bluesky(None);
        assert_eq!((settings.bluesky_handle(), settings.get_str("bluesky_app_password")), (None, Some("")));
    }

    #[tokio::test]
    async fn e621_checks_the_key_with_one_favorite() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/favorites.json")).and(query_param("limit", "1"))
            .and(header("user-agent", "tg-e621-favs/1.0 (by ann on e621)"))
            .respond_with(ResponseTemplate::new(200)).up_to_n_times(1).mount(&server).await;
        let http = reqwest::Client::new();
        check_e621(&http, &server.uri(), "ann", "key").await.unwrap();
        for (status, expected) in [(401, "refused"), (403, "refused"), (503, "error (503)")] {
            server.reset().await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(status)).mount(&server).await;
            let error = check_e621(&http, &server.uri(), "ann", "wrong").await.unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
        let error = check_e621(&http, "http://127.0.0.1:1", "ann", "key").await.unwrap_err().to_string();
        assert!(error.starts_with("e621 did not answer (ConnectError)"), "{error}");
    }

    #[test]
    fn the_page_must_send_a_json_object() {
        assert_eq!(parse_body(br#"{"a": 1}"#).unwrap()["a"], 1);
        assert_eq!(parse_body(b"[1]"), Err("Send a JSON object."));
        assert_eq!(parse_body(b"nope"), Err("Send JSON."));
        assert_eq!(parse_body(b""), Err("Send JSON."));
        assert!(is_whole(&json!(3)) && !is_whole(&json!(true)) && !is_whole(&json!(3.5)));
    }

    #[test]
    fn the_kde_scheme_becomes_css_variables() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("kdeglobals");
        std::fs::write(
            &file,
            "[Colors:Window]\nBackgroundNormal=34,34,34\nForegroundNormal=239,240,241\n\
             [Colors:Selection]\nBackgroundNormal=13,160,142\nForegroundNormal=bad\n",
        )
        .unwrap();
        let colors = kde_colors(&file);
        assert_eq!(colors["--chrome-bg"], "rgba(34,34,34,1)");
        assert_eq!(colors["--chrome-toolbar"], "rgba(34,34,34,1)"); // no header colors: the window's
        assert_eq!(colors["--chrome-hover"], "rgba(13,160,142,0.25)");
        assert!(!colors.contains_key("--chrome-select-text"));
    }

    #[test]
    fn no_kde_means_the_default_look() {
        assert!(kde_colors(Path::new("/nowhere/kdeglobals")).is_empty());
        assert!(desktop_colors().is_object());
    }
}
