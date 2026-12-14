//! Which addresses each window may show.
use url::Url;

pub const FA_HOSTS: &[&str] = &["www.furaffinity.net", "furaffinity.net"];
pub const X_HOSTS: &[&str] = &["x.com", "twitter.com", "mobile.x.com"];

/// A plain https page of one of `hosts`: default port, no user name or password.
pub fn site_page(url: &Url, hosts: &[&str]) -> bool {
    // On Linux the rule also sees the frames inside a page: the empty ones pages build, and Cloudflare's browser check.
    if matches!(url.as_str(), "about:blank" | "about:srcdoc") {
        return true;
    }
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| hosts.contains(&host) || host == CLOUDFLARE_CHECK)
}

/// Where Cloudflare's "verify you are human" check loads from, inside Fur Affinity's and X's pages.
const CLOUDFLARE_CHECK: &str = "challenges.cloudflare.com";

/// Whether the main window may show `url`: only the program's own server.
pub fn is_own_page(url: &Url, origin: &Url) -> bool {
    url.origin() == origin.origin()
}

/// Links that leave the program go to the system browser, and only when they are https.
pub fn opens_externally(url: &Url) -> bool {
    url.scheme() == "https"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn site_page_accepts_only_plain_https_pages_of_the_site() {
        assert!(site_page(&url("https://www.furaffinity.net/view/1/"), FA_HOSTS));
        assert!(site_page(&url("https://furaffinity.net/"), FA_HOSTS));
        assert!(!site_page(&url("http://www.furaffinity.net/"), FA_HOSTS));
        assert!(!site_page(&url("https://www.furaffinity.net.evil.example/"), FA_HOSTS));
        assert!(!site_page(&url("https://user:pw@www.furaffinity.net/"), FA_HOSTS));
        assert!(!site_page(&url("https://www.furaffinity.net:8443/"), FA_HOSTS));
        assert!(!site_page(&url("https://x.com/"), FA_HOSTS));
        assert!(site_page(&url("https://mobile.x.com/i/status/1"), X_HOSTS));
        assert!(site_page(&url("https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/g/turnstile/if/ov2/av0/rcv/x"), FA_HOSTS));
        assert!(site_page(&url("about:blank"), FA_HOSTS) && site_page(&url("about:srcdoc"), FA_HOSTS));
        assert!(!site_page(&url("https://cloudflare.com/"), FA_HOSTS));
        assert!(!site_page(&url("https://evil.example/x.com"), X_HOSTS));
    }

    #[test]
    fn main_window_stays_on_its_origin() {
        let origin = url("http://127.0.0.1:4000");
        assert!(is_own_page(&url("http://127.0.0.1:4000/searches"), &origin));
        assert!(!is_own_page(&url("http://127.0.0.1:4001/"), &origin));
        assert!(!is_own_page(&url("http://localhost:4000/"), &origin));
        assert!(!is_own_page(&url("https://127.0.0.1:4000/"), &origin));
    }

    #[test]
    fn only_https_links_open_in_the_browser() {
        assert!(opens_externally(&url("https://e621.net/posts/1")));
        assert!(!opens_externally(&url("http://e621.net/")));
        assert!(!opens_externally(&url("file:///etc/passwd")));
        assert!(!opens_externally(&url("javascript:alert(1)")));
    }
}
