//! Album covers, from whichever address a provider gave.

use reqwest::Client;

use super::http;
use crate::contracts::{Answer, Outcome, Pictures, Provider};

pub struct WebPictures(Client);

impl WebPictures {
    pub fn new(client: Client) -> Self {
        Self(client)
    }
}

impl Provider for WebPictures {
    fn id(&self) -> &'static str {
        "web"
    }

    fn name(&self) -> &'static str {
        "the web"
    }
}

impl Pictures for WebPictures {
    fn picture<'a>(&'a self, url: &'a str) -> Answer<'a, Outcome<Vec<u8>>> {
        Box::pin(async move { http::download(&self.0, url).await.into() })
    }

    /// Only the Cover Art Archive: each of its pictures is a redirect or two to
    /// the Internet Archive, and the browser asks for them again every visit.
    fn is_slow(&self, url: &str) -> bool {
        let id = url
            .strip_prefix("https://coverartarchive.org/release-group/")
            .and_then(|rest| rest.strip_suffix("/front-250"));
        id.is_some_and(|id| {
            id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> WebPictures {
        WebPictures::new(Client::new())
    }

    #[test]
    fn only_the_picture_hosts_of_the_providers_are_fetched_from() {
        for url in [
            "https://coverartarchive.org/release-group/1b022e01-4da6-387b-8658-8678046e4cef/front-250",
            "https://cdn-images.dzcdn.net/images/cover/ab/500x500-000000-80-0-0.jpg",
            "https://is1-ssl.mzstatic.com/image/thumb/Music/ab/600x600bb.jpg",
            "https://i.discogs.com/abc/R-1.jpeg",
            "https://r2.theaudiodb.com/images/media/artist/thumb/ab.jpg",
        ] {
            assert!(web().serves(url), "{url}");
        }
        for url in [
            "http://i.discogs.com/abc.jpg",
            "https://i.discogs.com.evil.test/abc.jpg",
            "https://i.discogs.com@evil.test/abc.jpg",
            "https://evil.test/i.discogs.com/abc.jpg",
            "https://notdzcdn.net/abc.jpg",
            "https://evil.test?.dzcdn.net/abc.jpg",
            "https://evil.test\\.dzcdn.net/abc.jpg",
            "https://127.0.0.1/abc.jpg",
            "not an address",
        ] {
            assert!(!web().serves(url), "{url}");
        }
    }

    #[test]
    fn small_pictures_are_asked_for_where_a_service_has_them() {
        let small = |url| web().small(url);
        assert_eq!(
            small("https://cdn-images.dzcdn.net/images/cover/ab/500x500-000000-80-0-0.jpg"),
            "https://cdn-images.dzcdn.net/images/cover/ab/250x250-000000-80-0-0.jpg"
        );
        assert_eq!(
            small("https://is1-ssl.mzstatic.com/image/thumb/Music/ab/600x600bb.jpg"),
            "https://is1-ssl.mzstatic.com/image/thumb/Music/ab/250x250bb.jpg"
        );
        let same = "https://i.discogs.com/abc/R-1.jpeg";
        assert_eq!(small(same), same);
    }
}
