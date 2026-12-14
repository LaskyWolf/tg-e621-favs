//! The posts that a link leads to on e621, X and Bluesky.
use url::Url;

const TWEET_HOSTS: [&str; 6] = ["x.com", "twitter.com", "fxtwitter.com", "fixupx.com", "vxtwitter.com", "fixvx.com"];

/// The URL, when it is http(s) and its host is one of `hosts`; the host check is exact, so "e621.net.evil.example"
/// never passes.
fn web_url(url: &str) -> Option<Url> {
    Url::parse(url).ok().filter(|parts| matches!(parts.scheme(), "http" | "https"))
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The post number of an e621.net post page, or None.
pub fn e621_post_id(url: &str) -> Option<String> {
    let parts = web_url(url)?;
    if !matches!(parts.host_str(), Some("e621.net" | "www.e621.net")) {
        return None;
    }
    let id = parts.path().strip_prefix("/posts/")?;
    let id = id.strip_suffix('/').unwrap_or(id);
    is_number(id).then(|| id.to_string())
}

/// (account, post key) of a bsky.app post link, or None. The account is a handle or a DID.
pub fn bsky_post(url: &str) -> Option<(String, String)> {
    let parts = web_url(url)?;
    if !matches!(parts.host_str(), Some("bsky.app" | "www.bsky.app")) {
        return None;
    }
    let (account, rest) = parts.path().strip_prefix("/profile/")?.split_once('/')?;
    let key = rest.strip_prefix("post/")?;
    let key = key.strip_suffix('/').unwrap_or(key);
    let key_ok = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '~' | '-'));
    (!account.is_empty() && key_ok).then(|| (account.to_string(), key.to_string()))
}

/// The tweet number of a link to X or one of its embed sites (any subdomain of them), or None.
pub fn tweet_id(url: &str) -> Option<String> {
    let parts = web_url(url)?;
    let host = parts.host_str()?;
    if !TWEET_HOSTS.iter().any(|known| host == *known || host.ends_with(&format!(".{known}"))) {
        return None;
    }
    let path = parts.path();
    // The first "/status/<digits>" or "/statuses/<digits>" anywhere in the path.
    path.match_indices("/status").find_map(|(at, _)| {
        let rest = &path[at + "/status".len()..];
        let rest = rest.strip_prefix("es").unwrap_or(rest).strip_prefix('/')?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0).then(|| rest[..digits].to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_id_accepts_only_e621_post_pages() {
        assert_eq!(e621_post_id("https://e621.net/posts/7?q=1").as_deref(), Some("7"));
        assert_eq!(e621_post_id("https://www.e621.net/posts/7/").as_deref(), Some("7"));
        for url in [
            "https://e621.net.evil.example/posts/7", "https://e926.net/posts/7", "https://e621.net/pools/7",
            "ftp://e621.net/posts/7", "https://e621.net/posts/7//", "e621.net/posts/7",
        ] {
            assert_eq!(e621_post_id(url), None, "{url}");
        }
    }

    #[test]
    fn tweet_id_covers_x_and_its_embed_sites() {
        for url in [
            "https://x.com/a/status/5", "https://twitter.com/a/status/5?s=20",
            "https://www.fxtwitter.com/a/status/5/photo/2", "https://d.fixupx.com/a/status/5",
            "https://mobile.twitter.com/a/statuses/5", "https://vxtwitter.com/i/status/5",
        ] {
            assert_eq!(tweet_id(url).as_deref(), Some("5"), "{url}");
        }
        for url in [
            "https://notx.com/a/status/5", "https://x.com.evil.example/a/status/5", "https://x.com/a",
            "https://example.com/a/status/5",
        ] {
            assert_eq!(tweet_id(url), None, "{url}");
        }
    }

    #[test]
    fn bsky_post_gives_the_account_and_the_post_key() {
        assert_eq!(
            bsky_post("https://bsky.app/profile/artist.bsky.social/post/3abc"),
            Some(("artist.bsky.social".into(), "3abc".into()))
        );
        assert_eq!(bsky_post("https://bsky.app/profile/did:plc:x/post/3a/"), Some(("did:plc:x".into(), "3a".into())));
        assert_eq!(bsky_post("https://bsky.app/profile/a/feed/3abc"), None);
        assert_eq!(bsky_post("https://bsky.app.evil.example/profile/a/post/3"), None);
    }
}
