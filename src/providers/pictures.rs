//! Album covers, from whichever address a provider gave.

use reqwest::Client;

use super::http;
use crate::contracts::{Answer, Outcome, Pictures, Provider};

/// Where the providers keep their pictures. A name with a leading dot stands
/// for every host under it.
const HOSTS: [&str; 5] = [
    // MusicBrainz
    "coverartarchive.org",
    // Deezer
    ".dzcdn.net",
    // iTunes
    ".mzstatic.com",
    // Discogs
    "i.discogs.com",
    // TheAudioDB
    ".theaudiodb.com",
];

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

    fn serves(&self, url: &str) -> bool {
        let host = url.strip_prefix("https://").and_then(|rest| {
            let host = rest.split('/').next()?;
            // A host name and nothing else: no login, port or other trick.
            let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
            host.bytes().all(plain).then_some(host)
        });
        host.is_some_and(|host| {
            HOSTS.iter().any(|known| match known.strip_prefix('.') {
                Some(_) => host.ends_with(known),
                None => host == *known,
            })
        })
    }

    /// Deezer and iTunes put the size into the address. The Cover Art Archive's
    /// address is of its small picture already, and Discogs has no other.
    fn small(&self, url: &str) -> String {
        if url.contains(".dzcdn.net/") {
            url.replace("/500x500-", "/250x250-")
        } else if url.contains(".mzstatic.com/") {
            url.replace("/600x600bb.", "/250x250bb.")
        } else {
            url.to_owned()
        }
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
            "https://is1-ssl.mzstatic.com/image/thumb/Music/ab/300x300bb.jpg",
            "https://i.discogs.com/abc/R-1.jpeg",
        ] {
            assert!(web().serves(url), "{url}");
        }
        for url in [
            // No provider gives pictures from here.
            "https://r2.theaudiodb.com/images/media/artist/thumb/ab.jpg",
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
        // Any other address is asked for as it is: iTunes pictures are small
        // already, and a Discogs address is signed.
        for same in [
            "https://is1-ssl.mzstatic.com/image/thumb/Music/ab/cd.jpg/300x300bb.jpg",
            "https://i.discogs.com/abc/R-1.jpeg",
            "https://cdn-images.dzcdn.net/images/cover/ab/56x56.jpg",
        ] {
            assert_eq!(small(same), same);
        }
    }
}
