//! What talking to the web services shares: retries, their limits, and the errors that fail one message.
use std::time::Duration;

/// Seconds to wait before each new try after a timeout, a dropped connection or a server error.
pub const RETRY_WAITS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];
pub const TEMPORARY: [u16; 4] = [500, 502, 503, 504];
pub const MAX_IMAGE_BYTES: usize = 50 * 1024 * 1024;

/// The client every web service is asked with. Fluffle refuses a request without a User-Agent (400), and a stuck
/// answer gives up after a minute.
pub fn http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().user_agent("tg-e621-favs/1.0").timeout(Duration::from_secs(60)).build()
}

/// A service keeps refusing requests, so later messages would fail too and the run stops.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct LimitReached(pub String);

/// What went wrong on a try that was followed by another.
#[derive(Debug)]
pub enum Problem {
    Status(u16),
    Transport(reqwest::Error),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Status(status) => write!(f, "{status}"),
            Problem::Transport(error) => write!(f, "{error}"),
        }
    }
}

/// Whether the request failed in transit (not because of its content): a timeout, a connection that could not be
/// made or dropped.
fn is_transport(error: &reqwest::Error) -> bool {
    error.is_timeout() || error.is_connect() || error.is_request()
}

/// Whether a request that failed with this transport error can be sent again: always when a lost answer costs
/// nothing, otherwise only when the request never reached the service.
pub fn may_resend(error: &reqwest::Error, lost_answers: bool) -> bool {
    lost_answers || error.is_connect()
}

/// `send()`, tried again after RETRY_WAITS when the answer is a timeout, a dropped connection or a server error
/// (500, 502, 503, 504). The last try's answer or error is returned, so an exhausted server error is a response.
///
/// `send` builds and sends one request each time it is called. With `lost_answers = false`, a request that may have
/// reached the service but whose answer never came is not sent again: SauceNAO counts such a search. Each failed try
/// is added to `failed` when given.
pub async fn patiently<F, Fut>(
    send: F,
    lost_answers: bool,
    failed: Option<&mut Vec<Problem>>,
) -> Result<reqwest::Response, reqwest::Error>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    patiently_after(&RETRY_WAITS, send, lost_answers, failed).await
}

/// patiently() with its own waits, so a test need not wait seconds.
pub async fn patiently_after<F, Fut>(
    waits: &[Duration],
    mut send: F,
    lost_answers: bool,
    mut failed: Option<&mut Vec<Problem>>,
) -> Result<reqwest::Response, reqwest::Error>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    for wait in waits.iter().map(Some).chain([None]) {
        let problem = match send().await {
            Ok(response) if wait.is_none() || !TEMPORARY.contains(&response.status().as_u16()) => return Ok(response),
            Ok(response) => Problem::Status(response.status().as_u16()),
            Err(error) if wait.is_none() || !is_transport(&error) || !may_resend(&error, lost_answers) => {
                return Err(error);
            }
            Err(error) => Problem::Transport(error),
        };
        if let Some(failed) = failed.as_deref_mut() {
            failed.push(problem);
        }
        if let Some(wait) = wait {
            tokio::time::sleep(*wait).await;
        }
    }
    unreachable!("the last try returns above")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::matchers::{any, header};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const NO_WAIT: [Duration; 3] = [Duration::ZERO; 3];

    async fn ask(url: &str, lost_answers: bool) -> (Result<u16, reqwest::Error>, usize, Vec<Problem>) {
        let tries = AtomicUsize::new(0);
        let client = reqwest::Client::new();
        let mut failed = vec![];
        let result = patiently_after(
            &NO_WAIT,
            || {
                tries.fetch_add(1, Ordering::SeqCst);
                client.get(url).send()
            },
            lost_answers,
            Some(&mut failed),
        )
        .await;
        (result.map(|response| response.status().as_u16()), tries.into_inner(), failed)
    }

    async fn server(answers: &[u16]) -> MockServer {
        let server = MockServer::start().await;
        for (index, status) in answers.iter().enumerate() {
            let mock = Mock::given(any()).respond_with(ResponseTemplate::new(*status));
            // the last answer repeats; each earlier one is used once, in order
            let mock = if index + 1 < answers.len() { mock.up_to_n_times(1) } else { mock };
            mock.mount(&server).await;
        }
        server
    }

    #[tokio::test]
    async fn a_server_error_is_tried_again() {
        let server = server(&[503, 502, 200]).await;
        let (answer, tries, failed) = ask(&server.uri(), true).await;
        assert_eq!((answer.ok(), tries, failed.len()), (Some(200), 3, 2));
    }

    #[tokio::test]
    async fn after_the_last_try_the_answer_is_kept() {
        let server = server(&[500]).await;
        let (answer, tries, _) = ask(&server.uri(), true).await;
        assert_eq!((answer.ok(), tries), (Some(500), 4));
    }

    #[tokio::test]
    async fn other_answers_are_not_tried_again() {
        for status in [200, 401, 404, 429] {
            let server = server(&[status]).await;
            let (answer, tries, _) = ask(&server.uri(), true).await;
            assert_eq!((answer.ok(), tries), (Some(status), 1));
        }
    }

    #[tokio::test]
    async fn a_refused_connection_is_tried_again_and_the_last_error_is_kept() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", closed.local_addr().unwrap());
        drop(closed);
        for lost_answers in [true, false] {
            // a connection that never opened never reached the service, so it can always be sent again
            let (answer, tries, failed) = ask(&url, lost_answers).await;
            assert_eq!((answer.is_err(), tries, failed.len()), (true, 4, 3));
        }
    }

    #[tokio::test]
    async fn a_lost_answer_is_not_resent_when_it_may_have_counted() {
        // a server that reads the request and hangs up without answering
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buffer).await;
            }
        });
        let (answer, tries, _) = ask(&url, false).await;
        assert_eq!((answer.is_err(), tries), (true, 1));
        let (answer, tries, _) = ask(&url, true).await;
        assert_eq!((answer.is_err(), tries), (true, 4));
    }

    #[tokio::test]
    async fn every_request_names_the_program_because_fluffle_refuses_one_without() {
        let server = MockServer::start().await;
        Mock::given(header("user-agent", "tg-e621-favs/1.0")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        Mock::given(any()).respond_with(ResponseTemplate::new(400)).mount(&server).await;
        let answer = http_client().unwrap().get(server.uri()).send().await.unwrap();
        assert_eq!(answer.status(), 200);
    }
}
