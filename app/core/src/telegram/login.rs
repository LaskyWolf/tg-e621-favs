//! Where the login stands, read from TDLib's authorization states.

use serde::Serialize;
use serde_json::Value;

/// The step the account's login is at. The welcome screen's steps: `step()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum LoginState {
    /// TDLib is opening its database.
    Starting,
    /// Needs the phone number.
    Phone,
    /// Needs the code Telegram sent. `sent_by` says where, in a sentence; `other_way` is true when Telegram can send
    /// it another way (`resendAuthenticationCode`).
    Code { sent_by: String, other_way: bool },
    /// Waits for the Telegram app on a phone to scan `link` as a QR code (Settings → Devices → Link Desktop Device).
    /// Telegram replaces the link every half minute.
    Qr { link: String },
    /// Needs the two-step-verification password.
    Password { hint: String },
    /// The number has no Telegram account yet. Signing up is not supported: use the Telegram app.
    Registration,
    /// Logged in.
    Ready,
    /// TDLib is closed (after log out or close).
    Closed,
    /// A step this program cannot do (e-mail login, QR confirmation, Premium purchase).
    Unsupported,
}

impl LoginState {
    /// "starting", "phone", "code", "qr", "password", "registration", "ready", "closed" or "unsupported".
    pub fn step(&self) -> &'static str {
        match self {
            LoginState::Starting => "starting",
            LoginState::Phone => "phone",
            LoginState::Code { .. } => "code",
            LoginState::Qr { .. } => "qr",
            LoginState::Password { .. } => "password",
            LoginState::Registration => "registration",
            LoginState::Ready => "ready",
            LoginState::Closed => "closed",
            LoginState::Unsupported => "unsupported",
        }
    }

    /// Reads a TDLib `AuthorizationState` object.
    pub(super) fn from_json(state: &Value) -> LoginState {
        match state["@type"].as_str().unwrap_or_default() {
            "authorizationStateWaitTdlibParameters" | "authorizationStateLoggingOut" | "authorizationStateClosing" => LoginState::Starting,
            "authorizationStateWaitPhoneNumber" => LoginState::Phone,
            "authorizationStateWaitCode" => {
                let info = &state["code_info"];
                LoginState::Code { sent_by: sent_by(info), other_way: info["next_type"].is_object() }
            }
            "authorizationStateWaitOtherDeviceConfirmation" => {
                LoginState::Qr { link: state["link"].as_str().unwrap_or_default().to_string() }
            }
            "authorizationStateWaitPassword" => LoginState::Password { hint: state["password_hint"].as_str().unwrap_or_default().to_string() },
            "authorizationStateWaitRegistration" => LoginState::Registration,
            "authorizationStateReady" => LoginState::Ready,
            "authorizationStateClosed" => LoginState::Closed,
            _ => LoginState::Unsupported,
        }
    }
}

/// Where Telegram sent the login code, from a TDLib `authenticationCodeInfo`.
fn sent_by(info: &Value) -> String {
    let phone = info["phone_number"].as_str().filter(|phone| !phone.is_empty()).map(|phone| format!("+{}", phone.trim_start_matches('+')));
    let to = phone.as_deref().unwrap_or("your phone");
    match info["type"]["@type"].as_str().unwrap_or_default() {
        "authenticationCodeTypeTelegramMessage" => {
            format!("Telegram sent the code for {to} as a message from \"Telegram\" in the Telegram app on your other devices.")
        }
        "authenticationCodeTypeSms" | "authenticationCodeTypeSmsWord" | "authenticationCodeTypeSmsPhrase" => {
            format!("Telegram sent the code by SMS to {to}.")
        }
        "authenticationCodeTypeCall" => format!("Telegram is calling {to} to read you the code."),
        "authenticationCodeTypeFlashCall" | "authenticationCodeTypeMissedCall" => {
            format!("Telegram will call {to}: the last digits of the calling number are the code.")
        }
        "authenticationCodeTypeFragment" => "Telegram sent the code to your number on fragment.com.".into(),
        // Delivered to Telegram's official phone apps through Firebase, which no other program can receive.
        "authenticationCodeTypeFirebaseAndroid" | "authenticationCodeTypeFirebaseIos" => {
            "Telegram wants to send the code in a way only its official phone app can receive. Ask for it another way.".into()
        }
        other => {
            eprintln!("[developer] Telegram sent the login code in an unknown way: {other}");
            "Telegram sent a code. Look in the Telegram app and in your SMS.".into()
        }
    }
}

/// Whether TDLib reaches Telegram, from its connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Connecting,
    /// Offline: the page shows "Telegram could not be reached" with a Try again button.
    WaitingForNetwork,
    Ready,
}

impl Connection {
    pub(super) fn from_json(state: &Value) -> Connection {
        match state["@type"].as_str().unwrap_or_default() {
            "connectionStateReady" => Connection::Ready,
            "connectionStateWaitingForNetwork" => Connection::WaitingForNetwork,
            _ => Connection::Connecting,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Status {
    pub login: LoginState,
    pub connection: Connection,
    /// How many login updates arrived: a new number moves Code to Code, which only this shows.
    pub login_updates: u64,
}

impl Status {
    pub(super) fn new() -> Status {
        Status { login: LoginState::Starting, connection: Connection::Connecting, login_updates: 0 }
    }

    /// Applies one update; others are ignored.
    pub(super) fn apply(&mut self, update: &Value) {
        match update["@type"].as_str() {
            Some("updateAuthorizationState") => {
                self.login = LoginState::from_json(&update["authorization_state"]);
                self.login_updates += 1;
            }
            Some("updateConnectionState") => self.connection = Connection::from_json(&update["state"]),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn authorization_states_become_welcome_screen_steps() {
        let step = |kind: &str| LoginState::from_json(&json!({"@type": kind})).step();
        assert_eq!(step("authorizationStateWaitPhoneNumber"), "phone");
        assert_eq!(step("authorizationStateWaitCode"), "code");
        assert_eq!(step("authorizationStateWaitPassword"), "password");
        assert_eq!(step("authorizationStateReady"), "ready");
        assert_eq!(step("authorizationStateClosed"), "closed");
        assert_eq!(step("authorizationStateWaitTdlibParameters"), "starting");
        assert_eq!(step("authorizationStateWaitEmailAddress"), "unsupported");
        let hinted = LoginState::from_json(&json!({"@type": "authorizationStateWaitPassword", "password_hint": "pet"}));
        assert_eq!(hinted, LoginState::Password { hint: "pet".into() });
    }

    #[test]
    fn the_code_step_says_where_the_code_went_and_whether_it_can_come_another_way() {
        let wait = |kind: &str, next: Value| LoginState::from_json(&json!({"@type": "authorizationStateWaitCode",
            "code_info": {"phone_number": "393331234567", "type": {"@type": kind}, "next_type": next}}));
        assert_eq!(wait("authenticationCodeTypeSms", json!({"@type": "authenticationCodeTypeCall"})),
                   LoginState::Code { sent_by: "Telegram sent the code by SMS to +393331234567.".into(), other_way: true });
        let LoginState::Code { sent_by, other_way } = wait("authenticationCodeTypeFirebaseAndroid", Value::Null) else { panic!() };
        assert!(sent_by.contains("Ask for it another way"), "{sent_by}");
        assert!(!other_way);
        let LoginState::Code { sent_by, .. } = wait("authenticationCodeTypeTelegramMessage", Value::Null) else { panic!() };
        assert!(sent_by.contains("Telegram app"), "{sent_by}");
    }

    #[test]
    fn updates_move_the_status() {
        let mut status = Status::new();
        status.apply(&json!({"@type": "updateAuthorizationState", "authorization_state": {"@type": "authorizationStateReady"}}));
        status.apply(&json!({"@type": "updateConnectionState", "state": {"@type": "connectionStateWaitingForNetwork"}}));
        status.apply(&json!({"@type": "updateNewChat"}));
        assert_eq!(status, Status { login: LoginState::Ready, connection: Connection::WaitingForNetwork, login_updates: 1 });
    }
}
