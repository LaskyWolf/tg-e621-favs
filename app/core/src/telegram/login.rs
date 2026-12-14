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
    /// Needs the code Telegram sent to the phone (or the Telegram app).
    Code,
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
    /// "starting", "phone", "code", "password", "registration", "ready", "closed" or "unsupported".
    pub fn step(&self) -> &'static str {
        match self {
            LoginState::Starting => "starting",
            LoginState::Phone => "phone",
            LoginState::Code => "code",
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
            "authorizationStateWaitCode" => LoginState::Code,
            "authorizationStateWaitPassword" => LoginState::Password { hint: state["password_hint"].as_str().unwrap_or_default().to_string() },
            "authorizationStateWaitRegistration" => LoginState::Registration,
            "authorizationStateReady" => LoginState::Ready,
            "authorizationStateClosed" => LoginState::Closed,
            _ => LoginState::Unsupported,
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
    fn updates_move_the_status() {
        let mut status = Status::new();
        status.apply(&json!({"@type": "updateAuthorizationState", "authorization_state": {"@type": "authorizationStateReady"}}));
        status.apply(&json!({"@type": "updateConnectionState", "state": {"@type": "connectionStateWaitingForNetwork"}}));
        status.apply(&json!({"@type": "updateNewChat"}));
        assert_eq!(status, Status { login: LoginState::Ready, connection: Connection::WaitingForNetwork, login_updates: 1 });
    }
}
