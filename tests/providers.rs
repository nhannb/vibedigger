//! The metadata providers against made-up servers.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vibedigger::contracts::{
    ArtistRef, ArtistRegistry, Biographer, Clips, Discography, FileSharing, LibraryPath,
    ListeningHistory, Lyrics, LyricsSource, MediaServer, Outcome, PathMapping, Period,
    ProviderError, ReleaseSong, SimilarArtists, Singing, SoundRegistry, TorrentClient,
    TorrentSearch, TorrentSource, TorrentState, TransferState,
};
use vibedigger::providers::acoustid::AcoustId;
use vibedigger::providers::audiodb::AudioDb;
use vibedigger::providers::deezer::Deezer;
use vibedigger::providers::discogs::Discogs;
use vibedigger::providers::itunes::Itunes;
use vibedigger::providers::listenbrainz::{ListenBrainz, Plays};
use vibedigger::providers::lrclib::Lrclib;
use vibedigger::providers::musicbrainz::MusicBrainz;
use vibedigger::providers::plex::Plex;
use vibedigger::providers::prowlarr::Prowlarr;
use vibedigger::providers::qbittorrent::QBittorrent;
use vibedigger::providers::slskd::Slskd;
use vibedigger::providers::wikipedia::Wikipedia;
use vibedigger::rules::discography::ReleaseKind;
use wiremock::matchers::{
    body_json, body_partial_json, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const AIR: &str = "cb67438a-7f50-4f2b-a6f1-2bb2729fd538";

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn answer(server: &MockServer, at: &str, body: Value) {
    let mock = Mock::given(method("GET")).and(path(at));
    mock.respond_with(ok(body)).mount(server).await;
}

fn results<T>(outcome: Outcome<T>) -> T {
    match outcome {
        Outcome::Results(value) => value,
        Outcome::Empty => panic!("nothing was found"),
        Outcome::AccessError(error) => panic!("{error}"),
    }
}

fn deezer_albums(ids: std::ops::Range<u64>, next: Option<&str>) -> Value {
    let albums = ids.map(|id| {
        json!({"id": id, "title": format!("Album {id}"), "release_date": "1998-01-16",
               "record_type": "ep", "explicit_lyrics": false})
    });
    json!({"data": albums.collect::<Vec<_>>(), "next": next})
}

#[tokio::test]
async fn deezer_reads_every_page_of_releases() {
    let server = MockServer::start().await;
    for (index, body) in [
        ("0", deezer_albums(0..100, Some("more"))),
        ("100", deezer_albums(100..130, None)),
    ] {
        Mock::given(path("/artist/27/albums"))
            .and(query_param("index", index))
            .respond_with(ok(body))
            .mount(&server)
            .await;
    }
    let deezer = Deezer::new(client(), &server.uri());
    let releases = results(deezer.releases("27").await);
    assert_eq!(releases.len(), 130);
    assert_eq!(
        (releases[129].id.as_str(), releases[129].kind),
        ("129", ReleaseKind::Ep)
    );
    assert_eq!(
        (releases[0].tracks, releases[0].explicit),
        (None, Some(false))
    );
    // A Spotify id that starts with a digit is not asked about.
    assert_eq!(deezer.releases("5bPOuhK95").await, Outcome::Empty);
}

#[tokio::test]
async fn half_a_discography_is_an_error_and_not_a_list() {
    let server = MockServer::start().await;
    Mock::given(query_param("index", "0"))
        .respond_with(ok(deezer_albums(0..100, Some("more"))))
        .mount(&server)
        .await;
    let deezer = Deezer::new(client(), &server.uri());
    assert!(matches!(
        deezer.releases("27").await,
        Outcome::AccessError(_)
    ));
}

#[tokio::test]
async fn deezers_errors_come_with_status_200() {
    let error = |code: u32| json!({"error": {"type": "x", "message": "x", "code": code}});
    let server = MockServer::start().await;
    answer(&server, "/artist/1", error(800)).await;
    // The quota is used up once, and the second try works.
    Mock::given(path("/artist/2"))
        .respond_with(ok(error(4)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answer(&server, "/artist/2", json!({"id": 2, "name": "Air"})).await;

    let deezer = Deezer::new(client(), &server.uri());
    assert_eq!(deezer.artist("1").await, Outcome::Empty);
    let start = Instant::now();
    assert_eq!(results(deezer.artist("2").await).name, "Air");
    assert!(start.elapsed() >= Duration::from_secs(5), "did not wait");
}

#[tokio::test]
async fn deezer_songs() {
    let server = MockServer::start().await;
    let song = json!({"title": "Sexy Boy", "duration": 298, "track_position": 2, "disk_number": 1,
                      "isrc": "FRZ119700491", "artist": {"name": "Air"}});
    answer(&server, "/album/7/tracks", json!({"data": [song]})).await;
    let songs = results(Deezer::new(client(), &server.uri()).songs("7").await);
    assert_eq!((songs[0].number, songs[0].duration_ms), (2, Some(298_000)));
    assert_eq!(songs[0].isrc.as_deref(), Some("FRZ119700491"));
}

#[tokio::test]
async fn an_unreachable_service_is_an_outage() {
    // Nothing listens on port 1.
    let outcome = Deezer::new(client(), "http://127.0.0.1:1")
        .artist("1")
        .await;
    assert!(
        matches!(outcome, Outcome::AccessError(ProviderError::Unreachable(_))),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn itunes_reads_types_from_titles_and_tries_other_stores() {
    let server = MockServer::start().await;
    Mock::given(path("/lookup"))
        .and(query_param("country", "VN"))
        .respond_with(ok(
            json!({"results": [{"wrapperType": "artist", "artistId": 5}]}),
        ))
        .mount(&server)
        .await;
    let collection = |id: u32, name: &str, how: &str| {
        json!({"wrapperType": "collection", "collectionId": id, "collectionName": name,
               "collectionType": "Album", "trackCount": 3, "collectionExplicitness": how,
               "releaseDate": "1998-01-16T08:00:00Z",
               "artworkUrl100": "https://x/100x100bb.jpg"})
    };
    let albums = json!({"results": [
        {"wrapperType": "artist", "artistId": 5, "artistName": "Air"},
        collection(1, "Sexy Boy - Single", "notExplicit"),
        collection(2, "Premiers symptômes - EP", "explicit"),
        collection(3, "Moon Safari", "cleaned"),
    ]});
    Mock::given(path("/lookup"))
        .and(query_param("country", "US"))
        .respond_with(ok(albums))
        .mount(&server)
        .await;
    let itunes = Itunes::new(client(), &server.uri(), "vn");
    let releases = results(itunes.releases("5").await);
    let shape: Vec<_> = releases
        .iter()
        .map(|r| (r.title.as_str(), r.kind, r.explicit))
        .collect();
    assert_eq!(
        shape,
        [
            ("Sexy Boy", ReleaseKind::Single, Some(false)),
            ("Premiers symptômes", ReleaseKind::Ep, Some(true)),
            ("Moon Safari", ReleaseKind::Album, Some(false)),
        ]
    );
    assert_eq!(releases[0].date.as_deref(), Some("1998-01-16"));
    assert_eq!(
        releases[0].cover_url.as_deref(),
        Some("https://x/300x300bb.jpg")
    );
}

#[tokio::test]
async fn musicbrainz_completes_the_largest_official_edition_that_is_no_box_set() {
    let server = MockServer::start().await;
    let edition = |id: &str, status: &str, media: Value| json!({"id": id, "title": "Nevermind", "status": status, "date": "1991", "media": media});
    let cd = |tracks: u32| json!({"format": "CD", "track-count": tracks});
    let editions = json!({"releases": [
        edition("standard", "Official", json!([cd(13)])),
        edition("with-film", "Official", json!([cd(13), {"format": "DVD-Video", "track-count": 30}])),
        edition("deluxe", "Official", json!([cd(20), cd(20)])),
        edition("box", "Official", json!([cd(70)])),
        edition("bootleg", "Bootleg", json!([cd(50)])),
    ]});
    answer(&server, "/release", editions).await;
    let track = |title: &str| {
        json!({"position": 1, "title": title, "length": 301_000,
               "artist-credit": [{"name": "Nirvana", "joinphrase": " feat. "}, {"name": "Someone"}],
               "recording": {"id": "r", "isrcs": ["USGF19942501"]}})
    };
    let deluxe = json!({"id": "deluxe", "title": "Nevermind", "media": [
        {"format": "CD", "position": 1, "track-count": 1, "tracks": [track("Lithium")]},
        {"format": "CD", "position": 2, "track-count": 1, "tracks": [track("Aneurysm")]},
    ]});
    answer(&server, "/release/deluxe", deluxe).await;
    let songs = results(MusicBrainz::new(client(), &server.uri()).songs(AIR).await);
    let second = &songs[1];
    assert_eq!(
        (second.disc, second.title.as_str(), second.artist.as_str()),
        (2, "Aneurysm", "Nirvana feat. Someone")
    );
    assert_eq!(second.recording_mbid.as_deref(), Some("r"));
}

#[tokio::test]
async fn musicbrainz_lists_releases_and_knows_the_artist_elsewhere() {
    let server = MockServer::start().await;
    Mock::given(path("/release-group"))
        .and(query_param("offset", "0"))
        .and(query_param("release-group-status", "website-default"))
        .respond_with(ok(json!({"release-group-count": 2, "release-groups": [
            {"id": "a", "title": "Moon Safari", "primary-type": "Album", "first-release-date": "1998-01-16"},
            {"id": "b", "title": "Late Night Tales", "primary-type": "Album",
             "secondary-types": ["Compilation", "DJ-mix"], "first-release-date": ""},
        ]})))
        .mount(&server)
        .await;
    let artist = json!({"id": AIR, "name": "Air",
    "genres": [{"name": "pop", "count": 1}, {"name": "downtempo", "count": 9}],
    "relations": [
        {"url": {"resource": "https://www.deezer.com/artist/27"}},
        {"url": {"resource": "https://old.example"}, "ended": true},
        {"type": "no address"},
    ]});
    answer(&server, &format!("/artist/{AIR}"), artist).await;

    let musicbrainz = MusicBrainz::new(client(), &server.uri());
    let releases = results(musicbrainz.releases(AIR).await);
    assert_eq!(releases[1].kind, ReleaseKind::Compilation);
    assert_eq!(releases[1].also, ["Compilation", "DJ-mix"]);
    assert_eq!(releases[1].date, None);

    let record = results(musicbrainz.look_up(AIR).await);
    assert_eq!(record.genres, ["downtempo", "pop"]);
    assert_eq!(record.links.len(), 2);
    assert_eq!(
        musicbrainz.artist_id_in(&record.links[0]).as_deref(),
        Some(AIR)
    );
    let deezer = Deezer::new(client(), "");
    assert_eq!(deezer.artist_id_in(&record.links[1]).as_deref(), Some("27"));
}

#[tokio::test]
async fn a_busy_service_is_left_alone_as_long_as_it_asks() {
    let server = MockServer::start().await;
    Mock::given(query_param_is_missing("nothing"))
        .respond_with(ResponseTemplate::new(503).insert_header("retry-after", "2"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answer(
        &server,
        &format!("/artist/{AIR}"),
        json!({"id": AIR, "name": "Air"}),
    )
    .await;
    let start = Instant::now();
    let artist = MusicBrainz::new(client(), &server.uri()).artist(AIR).await;
    assert_eq!(results(artist).name, "Air");
    let waited = start.elapsed();
    assert!((2.0..3.5).contains(&waited.as_secs_f64()), "{waited:?}");
}

#[test]
fn artist_addresses_are_recognised() {
    let itunes = Itunes::new(client(), "", "US");
    for (url, id) in [
        ("https://music.apple.com/us/artist/air/5", Some("5")),
        ("https://itunes.apple.com/us/artist/id5", Some("5")),
        ("https://music.apple.com/us/album/5", None),
        ("https://evil.example/artist/5", None),
    ] {
        assert_eq!(itunes.artist_id_in(url).as_deref(), id, "{url}");
    }
    let deezer = Deezer::new(client(), "");
    for (url, id) in [
        ("https://www.deezer.com/en/artist/27", Some("27")),
        ("https://www.deezer.com/artist/27?x=1", Some("27")),
        ("https://www.deezer.com/album/27", None),
    ] {
        assert_eq!(deezer.artist_id_in(url).as_deref(), id, "{url}");
    }
}

#[tokio::test]
async fn a_biography_from_theaudiodb() {
    let server = MockServer::start().await;
    let known = json!({"artists": [{"idArtist": "111", "strBiography": " A French duo.\n"}]});
    for (id, body) in [(AIR, known), ("nobody", json!({"artists": null}))] {
        Mock::given(path("/artist-mb.php"))
            .and(query_param("i", id))
            .respond_with(ok(body))
            .mount(&server)
            .await;
    }
    let audiodb = AudioDb::new(client(), &server.uri());
    let about = results(audiodb.about(AIR, &[]).await);
    assert_eq!(about.text, "A French duo.");
    assert_eq!(about.url, "https://www.theaudiodb.com/artist/111");
    assert_eq!(audiodb.about("nobody", &[]).await, Outcome::Empty);
}

#[tokio::test]
async fn a_biography_from_wikipedia_by_way_of_wikidata() {
    let server = MockServer::start().await;
    let link = |title: &str| json!({"title": title});
    let item = json!({"entities": {"Q1": {"sitelinks":
        {"dewiki": link("Air"), "enwiki": link("Air (band)")}}}});
    Mock::given(path("/items"))
        .and(query_param("ids", "Q1"))
        .respond_with(ok(item))
        .mount(&server)
        .await;
    // Only an article in their own language, and one by a program.
    let item = json!({"entities": {"Q2": {"sitelinks":
        {"arzwiki": link("x"), "commonswiki": link("y"), "viwiki": link("Lân Nhã")}}}});
    Mock::given(path("/items"))
        .and(query_param("ids", "Q2"))
        .respond_with(ok(item))
        .mount(&server)
        .await;
    let page = json!({"extract": "Ca sĩ.", "fullurl": "https://vi.wikipedia.org/wiki/x"});
    answer(&server, "/vi", json!({"query": {"pages": [page]}})).await;
    let page = json!({"title": "Air (band)", "extract": "Air are a duo.",
                      "fullurl": "https://en.wikipedia.org/wiki/Air_(band)"});
    Mock::given(path("/en"))
        .and(query_param("titles", "Air (band)"))
        .respond_with(ok(json!({"query": {"pages": [page]}})))
        .mount(&server)
        .await;
    let at = |path: &str| format!("{}{path}", server.uri());
    let wikipedia = Wikipedia::new(client(), &at("/{language}"), &at("/items"));
    let links = ["https://www.wikidata.org/wiki/Q1".to_owned()];
    let about = results(wikipedia.about(AIR, &links).await);
    assert_eq!(about.text, "Air are a duo.");
    assert_eq!(about.url, "https://en.wikipedia.org/wiki/Air_(band)");
    assert_eq!(wikipedia.about(AIR, &[]).await, Outcome::Empty);
    let links = ["https://www.wikidata.org/wiki/Q2".to_owned()];
    assert_eq!(results(wikipedia.about(AIR, &links).await).text, "Ca sĩ.");
}

#[tokio::test]
async fn similar_artists_are_scored_against_the_best() {
    let server = MockServer::start().await;
    let row =
        |id: &str, name: &str, score: u32| json!({"artist_mbid": id, "name": name, "score": score});
    let rows = json!([
        row("b", "Zero 7", 50),
        row("a", "Röyksopp", 200),
        row(AIR, "Air", 900)
    ]);
    answer(&server, "/similar-artists/json", rows).await;
    let listenbrainz = ListenBrainz::new(client(), &server.uri());
    let air = ArtistRef {
        name: "Air".into(),
        mbid: Some(AIR.into()),
    };
    let similar = results(listenbrainz.similar_to(&air, 10).await);
    let similar: Vec<_> = similar.iter().map(|a| (a.name.as_str(), a.score)).collect();
    assert_eq!(similar, [("Röyksopp", 1.0), ("Zero 7", 0.25)]);
}

fn slskd(server: &MockServer) -> Slskd {
    let slskd = Slskd::new(client(), &server.uri(), "the key");
    slskd.with_poll(Duration::from_millis(5))
}

#[tokio::test]
async fn slskd_searches_and_cleans_up() {
    let server = MockServer::start().await;
    let search = "/api/v0/searches/s-1";
    Mock::given(method("POST"))
        .and(path("/api/v0/searches"))
        .and(header("x-api-key", "the key"))
        .and(body_partial_json(
            json!({"id": "s-1", "searchText": "Air Sexy Boy"}),
        ))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v0/searches"))
        .respond_with(ok(json!({"id": "s-1", "isComplete": false})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(search))
        .respond_with(ok(json!({"id": "s-1", "isComplete": false})))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    answer(
        &server,
        search,
        json!({"isComplete": true, "responseCount": 1}),
    )
    .await;
    let person = json!([{
        "username": "ann", "hasFreeUploadSlot": true, "queueLength": 0, "uploadSpeed": 9,
        "files": [{"filename": r"a\Air\Sexy Boy.FLAC", "size": 5, "length": 298,
                   "bitDepth": 16, "sampleRate": 44100, "extension": "", "isLocked": false}],
        "lockedFiles": [{"filename": r"a\Air\Sexy Boy.mp3", "size": 4, "bitRate": 320}]
    }]);
    answer(&server, &format!("{search}/responses"), person).await;
    Mock::given(method("DELETE"))
        .and(path(search))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let offers = results(slskd(&server).search("s-1", "Air Sexy Boy").await);
    assert_eq!(offers.len(), 2);
    assert_eq!(offers[0].quality.format, "flac");
    assert_eq!((offers[0].seconds, offers[0].is_locked), (Some(298), false));
    assert!(offers[1].is_locked);
}

#[tokio::test]
async fn slskd_asks_once_for_a_file_and_follows_it() {
    let server = MockServer::start().await;
    // A name with what would end a path.
    let at = "/api/v0/transfers/downloads/a%2Fb%20%3F";
    let row = |state: &str, requested: &str| {
        json!({"id": "t-1", "filename": r"x\y.flac", "state": state, "bytesTransferred": 3,
               "placeInQueue": 4, "requestedAt": requested, "exception": null})
    };
    Mock::given(method("POST"))
        .and(path(at))
        .and(body_json(json!([{"filename": r"x\y.flac", "size": 7}])))
        .respond_with(ok(
            json!({"enqueued": [row("Queued, Remotely", "")], "failed": []}),
        ))
        .mount(&server)
        .await;
    let old = row("Completed, Succeeded", "2026-01-01T00:00:00Z");
    let listed = json!({"username": "a/b ?", "directories": [{"directory": "x", "files": [old]}]});
    answer(&server, at, listed).await;
    let slskd = slskd(&server);
    let id = slskd.request("a/b ?", r"x\y.flac", 7).await.unwrap();
    assert_eq!(id.as_deref(), Some("t-1"));
    // One that ended before counts only if it was asked for since.
    let new_year = 1_767_225_600;
    let find = |since| slskd.find_transfer("a/b ?", r"x\y.flac", since);
    assert_eq!(find(new_year + 1).await, Outcome::Empty);
    assert_eq!(results(find(new_year).await).state, TransferState::Finished);
    for (state, expected) in [
        ("Queued, Remotely", TransferState::Waiting(Some(4))),
        ("InProgress", TransferState::Running),
        (
            "Completed, Rejected",
            TransferState::Failed("Completed, Rejected".into()),
        ),
    ] {
        Mock::given(path(format!("{at}/t-1")))
            .respond_with(ok(row(state, "")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        assert_eq!(
            results(slskd.transfer("a/b ?", "t-1").await).state,
            expected
        );
    }
}

#[tokio::test]
async fn a_request_for_a_file_is_not_repeated_after_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_json("User ann appears to be offline"))
        .expect(1)
        .mount(&server)
        .await;
    let answer = slskd(&server).request("ann", "x.flac", 7).await;
    let Err(ProviderError::BadResponse(text)) = answer else {
        panic!("{answer:?}")
    };
    assert!(text.ends_with("User ann appears to be offline"), "{text}");
}

#[tokio::test]
async fn acoustid_names_the_recordings_and_tells_a_wrong_key() {
    let server = MockServer::start().await;
    Mock::given(path("/lookup"))
        .and(header("acoustid-user-key", "user"))
        .and(query_param("client", "app"))
        .and(query_param("duration", "298"))
        .respond_with(ok(json!({"status": "ok", "results": [
            {"id": "x", "score": 0.97, "recordings": [
                {"id": "r-1", "title": "One More Time", "duration": 320.0, "artists": [
                    {"id": "a", "name": "Daft Punk", "joinphrase": " feat. "},
                    {"id": "b", "name": "Romanthony"}]},
                {"id": "r-2"}]},
            {"id": "y", "score": 0.4}
        ]})))
        .mount(&server)
        .await;
    let acoustid = AcoustId::new(client(), &server.uri(), "app", "user");
    let found = results(acoustid.identify("AQAD", 298).await);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].artist, "Daft Punk feat. Romanthony");
    assert_eq!(found[0].score, Some(0.97));

    server.reset().await;
    let refused = |code: u32| {
        let error = json!({"code": code, "message": "no"});
        ResponseTemplate::new(400).set_body_json(json!({"status": "error", "error": error}))
    };
    for (code, expected) in [
        (4, Err(ProviderError::Unauthorized)),
        (21, Err(ProviderError::Unauthorized)),
    ] {
        Mock::given(path("/lookup"))
            .respond_with(refused(code))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        assert_eq!(acoustid.check().await, expected);
    }
}

#[tokio::test]
async fn plex_looks_only_at_the_folders_that_changed() {
    let server = MockServer::start().await;
    let sections = json!({"MediaContainer": {"Directory": [
        {"key": "1", "type": "movie", "Location": [{"id": 1, "path": "/music"}]},
        {"key": "2", "type": "artist", "Location": [{"id": 2, "path": "/music"}]}]}});
    Mock::given(path("/library/sections"))
        .and(header("x-plex-token", "t"))
        .respond_with(ok(sections))
        .mount(&server)
        .await;
    Mock::given(path("/library/sections/2/refresh"))
        .and(query_param("path", "/music/Air/1998 - Moon Safari"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let music = |theirs: &str| PathMapping {
        ours: "/data/music".into(),
        theirs: theirs.into(),
    };
    let plex = Plex::new(client(), &server.uri(), "t", music("/music"));
    let folder = [LibraryPath::new("Air/1998 - Moon Safari").unwrap()];
    plex.folders_changed(&folder).await.unwrap();

    let lost = Plex::new(client(), &server.uri(), "t", music("/elsewhere"));
    let error = lost.check().await.unwrap_err().to_string();
    assert!(error.contains("media_server.music_path"), "{error}");
}

#[tokio::test]
async fn plex_scans_everything_if_it_takes_no_folder_but_not_too_often() {
    let server = MockServer::start().await;
    let sections = json!({"MediaContainer": {"Directory": [
        {"key": "2", "type": "artist", "Location": [{"path": "/music"}]}]}});
    answer(&server, "/library/sections", sections).await;
    let refresh = "/library/sections/2/refresh";
    Mock::given(path(refresh))
        .and(query_param_is_missing("path"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(refresh))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let music = PathMapping {
        ours: "/music".into(),
        theirs: "/music".into(),
    };
    let plex = Plex::new(client(), &server.uri(), "t", music);
    let folder = [LibraryPath::new("Air").unwrap()];
    plex.folders_changed(&folder).await.unwrap();
    // The folders stay on the list until the next scan is allowed.
    let again = plex.folders_changed(&folder).await;
    assert_eq!(again, Err(ProviderError::RateLimited));
}

#[tokio::test]
async fn listenbrainz_counts_plays() {
    let server = MockServer::start().await;
    let at = "/1/stats/user/a%20b/artists";
    let artists = json!({"payload": {"count": 2, "artists": [
        {"artist_name": "Air", "artist_mbid": AIR, "listen_count": 40},
        {"artist_name": "Zero 7", "artist_mbids": ["z"], "listen_count": 7},
        {"artist_name": "Air & Beck", "artist_mbids": [AIR, "b"], "listen_count": 1}]}});
    Mock::given(path(at))
        .and(query_param("range", "all_time"))
        .and(header("authorization", "Token secret"))
        .respond_with(ok(artists))
        .mount(&server)
        .await;
    Mock::given(path(at))
        .and(query_param("range", "month"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let plays = Plays::new(client(), &server.uri(), "a b", Some("secret"));
    let found = results(plays.top_artists(Period::AllTime, 100).await);
    let found: Vec<_> = found.iter().map(|a| (a.mbid.as_deref(), a.plays)).collect();
    assert_eq!(found, [(Some(AIR), 40), (Some("z"), 7), (None, 1)]);
    assert_eq!(plays.top_artists(Period::Month, 100).await, Outcome::Empty);
    let nobody = Plays::new(client(), &server.uri(), "nobody", None);
    let answer = nobody.top_artists(Period::AllTime, 1).await;
    assert!(matches!(
        answer,
        Outcome::AccessError(ProviderError::BadResponse(_))
    ));
}

#[tokio::test]
async fn albums_are_found_by_any_words() {
    let server = MockServer::start().await;
    let found = json!({"id": 7, "title": "Moon Safari", "nb_tracks": 10, "record_type": "album",
                       "artist": {"id": 27, "name": "Air"}});
    let search = Mock::given(path("/search/album")).and(query_param("q", "moon safari"));
    let body = json!({"data": [found]});
    search.respond_with(ok(body)).mount(&server).await;
    let mut whole = found.clone();
    whole["release_date"] = json!("1998-01-16");
    answer(&server, "/album/7", whole).await;
    let deezer = Deezer::new(client(), &server.uri());
    let albums = results(deezer.search_albums("moon safari", None).await);
    assert_eq!(
        (albums[0].artist_id.as_str(), albums[0].artist.as_str()),
        ("27", "Air")
    );
    let album = results(deezer.release("7").await);
    assert_eq!(album.release.date.as_deref(), Some("1998-01-16"));

    let item = json!({"wrapperType": "collection", "collectionType": "Album", "artistId": 5,
                      "artistName": "Air", "collectionId": 70, "collectionName": "Moon Safari",
                      "trackCount": 10, "releaseDate": "1998-01-16T08:00:00Z"});
    let list = json!({"resultCount": 1, "results": [item]});
    let search = Mock::given(path("/search")).and(query_param("term", "Air Moon Safari"));
    let search = search.and(query_param("entity", "album"));
    search.respond_with(ok(list.clone())).mount(&server).await;
    answer(&server, "/lookup", list).await;
    let itunes = Itunes::new(client(), &server.uri(), "US");
    let albums = results(itunes.search_albums("Moon Safari", Some("Air")).await);
    assert_eq!(albums[0].artist_id, "5");
    assert_eq!(results(itunes.release("70").await), albums[0]);

    let group = json!({"id": AIR, "title": "Moon Safari", "primary-type": "Album",
                       "first-release-date": "1998-01-16",
                       "artist-credit": [{"name": "AIR", "artist": {"id": AIR, "name": "Air"}}]});
    let search = Mock::given(path("/release-group")).and(query_param("query", "moon safari"));
    let search = search.and(query_param("dismax", "true"));
    let body = json!({"release-groups": [group]});
    search.respond_with(ok(body)).mount(&server).await;
    answer(&server, &format!("/release-group/{AIR}"), group).await;
    let musicbrainz = MusicBrainz::new(client(), &server.uri());
    let albums = results(musicbrainz.search_albums("moon safari", None).await);
    assert_eq!(albums[0].artist, "Air");
    assert_eq!(results(musicbrainz.release(AIR).await), albums[0]);
}

#[tokio::test]
async fn lyrics_from_lrclib() {
    let server = MockServer::start().await;
    let song = |title: &str| Singing {
        title: title.into(),
        artist: "Air feat. Beth Hirsch".into(),
        album: "Moon Safari".into(),
        duration_ms: 268_400,
    };
    let found = |artist: &str, seconds: f64, plain: Value, synced: Value| {
        json!({"id": 1, "trackName": "All I Need", "artistName": artist, "albumName": "x",
               "duration": seconds, "instrumental": false, "plainLyrics": plain,
               "syncedLyrics": synced})
    };
    let exact = found(
        "Air",
        268.0,
        json!("All I need"),
        json!("[00:20.10] All I need"),
    );
    Mock::given(path("/api/get"))
        .and(query_param("track_name", "All I Need"))
        .and(query_param("artist_name", "Air feat. Beth Hirsch"))
        .and(query_param("album_name", "Moon Safari"))
        .and(query_param("duration", "268"))
        .respond_with(ok(exact))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let lrclib = Lrclib::new(client(), &server.uri());
    let timed = Lyrics::Timed("[00:20.10] All I need".into());
    assert_eq!(results(lrclib.lyrics(&song("All I Need")).await), timed);

    // Without an exact match, only the same song by the same artist will do.
    let missing = json!({"code": 404, "name": "TrackNotFound", "message": "Failed to find"});
    Mock::given(path("/api/get"))
        .respond_with(ResponseTemplate::new(404).set_body_json(missing))
        .mount(&server)
        .await;
    let list = json!([
        found("Someone", 268.0, json!("no"), json!("[00:01.00] no")),
        found("Air", 300.0, json!("no"), json!("[00:01.00] no")),
        found("Air", 268.0, json!("plain"), Value::Null),
        found("Air", 270.0, Value::Null, json!("[00:01.00] yes")),
    ]);
    Mock::given(path("/api/search"))
        .and(query_param("track_name", "All I Need"))
        .and(query_param("artist_name", "Air"))
        .respond_with(ok(list))
        .mount(&server)
        .await;
    let timed = Lyrics::Timed("[00:01.00] yes".into());
    assert_eq!(results(lrclib.lyrics(&song("All I Need")).await), timed);
    Mock::given(path("/api/search"))
        .and(query_param("track_name", "Kelly"))
        .respond_with(ok(json!([])))
        .mount(&server)
        .await;
    assert_eq!(lrclib.lyrics(&song("Kelly")).await, Outcome::Empty);
    server.reset().await;
    let broken = Mock::given(path("/api/get")).respond_with(ResponseTemplate::new(400));
    broken.mount(&server).await;
    let answer = lrclib.lyrics(&song("Kelly")).await;
    assert!(matches!(answer, Outcome::AccessError(_)), "{answer:?}");
}

fn no_redirects() -> reqwest::Client {
    let client = reqwest::Client::builder().no_proxy();
    let client = client.redirect(reqwest::redirect::Policy::none());
    client.build().unwrap()
}

#[tokio::test]
async fn prowlarr_lists_torrents_without_its_key() {
    let server = MockServer::start().await;
    let link = |name: &str| format!("{}/1/download?apikey=SECRET&link={name}", server.uri());
    let list = json!([
        {"guid": "g1", "title": "Air - Moon Safari [FLAC]", "indexer": "site", "size": 300,
         "seeders": 4, "protocol": "torrent", "infoHash": "ABC", "downloadUrl": link("one")},
        {"guid": "g2", "title": "A magnet", "indexer": "site", "size": 300, "seeders": 4,
         "protocol": "torrent", "magnetUrl": "magnet:?xt=urn:btih:1"},
        {"guid": "g3", "title": "Usenet", "protocol": "usenet", "downloadUrl": link("two")},
    ]);
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "Air Moon Safari"))
        .and(query_param("categories", "3000"))
        .and(header("x-api-key", "SECRET"))
        .respond_with(ok(list))
        .mount(&server)
        .await;
    answer(
        &server,
        "/api/v1/indexer",
        json!([{"enable": true, "protocol": "usenet"}]),
    )
    .await;
    let prowlarr = Prowlarr::new(no_redirects(), &server.uri(), "SECRET");
    let found = results(prowlarr.search("Air Moon Safari").await);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].hash.as_deref(), Some("abc"));
    assert_eq!(found[1].link, "magnet:?xt=urn:btih:1");
    assert!(!format!("{found:?}").contains("SECRET"));
    let check = prowlarr.check().await;
    assert!(
        matches!(check, Err(ProviderError::BadResponse(_))),
        "{check:?}"
    );

    let one = &found[0].link;
    let get = |to| {
        Mock::given(path("/1/download"))
            .respond_with(to)
            .up_to_n_times(1)
    };
    let file = ResponseTemplate::new(200).set_body_bytes(b"d4:infode".as_slice());
    get(file).mount(&server).await;
    let source = results(prowlarr.fetch(one).await);
    assert_eq!(source, TorrentSource::File(b"d4:infode".into()));
    let redirect = ResponseTemplate::new(301).insert_header("location", "magnet:?xt=urn:btih:2");
    get(redirect).mount(&server).await;
    let source = results(prowlarr.fetch(one).await);
    assert_eq!(
        source,
        TorrentSource::Magnet("magnet:?xt=urn:btih:2".into())
    );
    get(ResponseTemplate::new(200).set_body_string("<html>"))
        .mount(&server)
        .await;
    assert!(matches!(
        prowlarr.fetch(one).await,
        Outcome::AccessError(ProviderError::BadResponse(_))
    ));
}

#[tokio::test]
async fn prowlarrs_key_goes_nowhere_else() {
    let (server, site) = (MockServer::start().await, MockServer::start().await);
    let file = ResponseTemplate::new(200).set_body_bytes(b"d4:infode".as_slice());
    Mock::given(path("/file"))
        .respond_with(file)
        .mount(&site)
        .await;
    let away = ResponseTemplate::new(302).insert_header("location", format!("{}/file", site.uri()));
    Mock::given(path("/1/download"))
        .and(header("x-api-key", "SECRET"))
        .respond_with(away)
        .mount(&server)
        .await;
    let prowlarr = Prowlarr::new(no_redirects(), &server.uri(), "SECRET");
    results(
        prowlarr
            .fetch(&format!("{}/1/download?link=x", server.uri()))
            .await,
    );
    let asked = site.received_requests().await.unwrap();
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].headers.contains_key("x-api-key"));
}

fn qbittorrent(server: &MockServer) -> QBittorrent {
    let folders = PathMapping {
        ours: "/srv/torrents".into(),
        theirs: "/data".into(),
    };
    let login = Some(("admin", "p&ss"));
    QBittorrent::new(no_redirects(), &server.uri(), login, "music", folders)
}

/// Lets nobody in without the cookie, and has a torrent of ours and another.
async fn torrent_program() -> MockServer {
    let server = MockServer::start().await;
    let session = ResponseTemplate::new(200)
        .insert_header("set-cookie", "SID=abc; HttpOnly; path=/")
        .set_body_string("Ok.");
    Mock::given(path("/api/v2/auth/login"))
        .and(wiremock::matchers::body_string(
            "username=admin&password=p%26ss",
        ))
        .respond_with(session)
        .mount(&server)
        .await;
    let torrents = json!([
        {"hash": "theirs", "tags": "v-10, films", "state": "uploading", "save_path": "/data/x"},
        {"hash": "ours", "tags": "v-1", "state": "stoppedDL", "ratio": 1.5,
         "save_path": "/data/music", "download_path": "/data/part"},
    ]);
    Mock::given(path("/api/v2/torrents/info"))
        .and(header("cookie", "SID=abc"))
        .respond_with(ok(torrents))
        .mount(&server)
        .await;
    server
}

async fn denied(server: &MockServer) {
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(403))
        .with_priority(200)
        .mount(server)
        .await;
}

#[tokio::test]
async fn qbittorrent_logs_in_and_sees_only_our_torrent() {
    let server = torrent_program().await;
    denied(&server).await;
    let client = qbittorrent(&server);
    let found = results(client.find("v-1").await);
    assert_eq!(found.state, TorrentState::Stopped);
    assert!((found.ratio - 1.5).abs() < f64::EPSILON);
    let folders = ["/srv/torrents/music", "/srv/torrents/part"];
    assert_eq!(found.folders, folders.map(std::path::PathBuf::from));
    // Another one has a tag that starts the same.
    assert_eq!(client.find("v-").await, Outcome::Empty);
    assert!(client.knows("THEIRS").await.unwrap());
    let logins = server.received_requests().await.unwrap();
    let logins = logins
        .iter()
        .filter(|asked| asked.url.path().ends_with("login"));
    assert_eq!(logins.count(), 1);
}

#[tokio::test]
async fn a_wrong_password_is_said_once() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Fails."))
        .expect(1)
        .mount(&server)
        .await;
    denied(&server).await;
    let found = qbittorrent(&server).find("v-1").await;
    assert_eq!(found, Outcome::AccessError(ProviderError::Unauthorized));
}

#[tokio::test]
async fn qbittorrent_changes_nothing_without_our_label() {
    let server = torrent_program().await;
    let client = qbittorrent(&server);
    client.remove("v-2").await.unwrap();
    assert!(client.start("v-2").await.is_err());
    assert!(client.choose("v-2", &[0], false).await.is_err());
    let asked = server.received_requests().await.unwrap();
    let changes = asked.iter().filter(|one| one.method.as_str() == "POST");
    assert!(
        changes
            .into_iter()
            .all(|one| one.url.path().ends_with("login"))
    );
}

#[tokio::test]
async fn qbittorrent_downloads_the_files_that_are_wanted() {
    use wiremock::matchers::body_string;
    let server = torrent_program().await;
    let files = json!([
        {"index": 0, "name": "a/1.flac", "size": 100, "progress": 0.999, "priority": 0},
        {"index": 1, "name": "a/2.flac", "size": 100, "progress": 1.0, "priority": 1},
    ]);
    answer(&server, "/api/v2/torrents/files", files).await;
    let post = |at: &str, body: &str| {
        Mock::given(method("POST"))
            .and(path(format!("/api/v2/torrents/{at}")))
            .and(body_string(body))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
    };
    post("filePrio", "hash=ours&id=0%7C2&priority=0")
        .mount(&server)
        .await;
    // Version 4 has no "start".
    let missing = ResponseTemplate::new(404);
    let start = Mock::given(path("/api/v2/torrents/start"));
    start.respond_with(missing).mount(&server).await;
    post("resume", "hashes=ours").mount(&server).await;
    post("delete", "hashes=ours&deleteFiles=true")
        .mount(&server)
        .await;
    denied(&server).await;
    let client = qbittorrent(&server);
    let files = results(client.files("v-1").await);
    let files: Vec<_> = files
        .iter()
        .map(|file| (file.done, file.is_wanted))
        .collect();
    // Almost there is not there.
    assert_eq!(files, [(99, false), (100, true)]);
    client.choose("v-1", &[0, 2], false).await.unwrap();
    client.choose("v-1", &[], true).await.unwrap();
    client.start("v-1").await.unwrap();
    client.remove("v-1").await.unwrap();
}

#[tokio::test]
async fn qbittorrent_gets_a_stopped_torrent_in_a_folder_of_its_own() {
    let server = MockServer::start().await;
    let folder = ResponseTemplate::new(200).set_body_string("/data/torrents");
    let default = Mock::given(path("/api/v2/app/defaultSavePath"));
    default.respond_with(folder).mount(&server).await;
    answer(
        &server,
        "/api/v2/torrents/categories",
        json!({"music": {"savePath": "songs"}}),
    )
    .await;
    let add = || Mock::given(path("/api/v2/torrents/add"));
    let ok = ResponseTemplate::new(200).set_body_string("Ok.");
    add().respond_with(ok).up_to_n_times(2).mount(&server).await;
    let refused = ResponseTemplate::new(200).set_body_string("Fails.");
    add().respond_with(refused).mount(&server).await;

    let client = qbittorrent(&server);
    let folder = client.check().await.unwrap();
    assert_eq!(folder, std::path::Path::new("/srv/torrents/torrents/songs"));
    let file = TorrentSource::File(b"d4:infode".into());
    client.add(&file, "v-1").await.unwrap();
    let magnet = TorrentSource::Magnet("magnet:?xt=urn:btih:1".into());
    client.add(&magnet, "v-2").await.unwrap();
    let answer = client.add(&file, "v-3").await;
    assert!(
        matches!(answer, Err(ProviderError::BadResponse(_))),
        "{answer:?}"
    );

    let asked = server.received_requests().await.unwrap();
    let bodies = asked.iter().filter(|one| one.url.path().ends_with("add"));
    let bodies: Vec<_> = bodies
        .map(|one| String::from_utf8_lossy(&one.body))
        .collect();
    let has = |body: &str, name: &str, value: &str| {
        body.contains(&format!("name=\"{name}\"\r\n\r\n{value}\r\n"))
    };
    for (name, value) in [
        ("category", "music"),
        ("tags", "v-1"),
        ("stopped", "true"),
        ("paused", "true"),
        ("savepath", "/data/torrents/songs/v-1"),
        ("ratioLimit", "-1"),
    ] {
        assert!(has(&bodies[0], name, value), "{name}: {}", bodies[0]);
    }
    assert!(bodies[0].contains("\r\n\r\nd4:infode\r\n--"));
    // A magnet link has to run to learn its files.
    assert!(has(&bodies[1], "stopped", "false"));
    assert!(has(&bodies[1], "stopCondition", "MetadataReceived"));
    assert!(has(&bodies[1], "urls", "magnet:?xt=urn:btih:1"));
}

#[tokio::test]
async fn deezer_has_clips() {
    let server = MockServer::start().await;
    let song = |title: &str, artist: &str, duration: u64, clip: &str| json!({"title": title, "artist": {"name": artist}, "duration": duration, "preview": clip});
    let by_code = song("Another name", "Air", 1, "https://clips/code");
    answer(&server, "/track/isrc:FRZ119700491", by_code).await;
    answer(
        &server,
        "/track/isrc:FRZ119700492",
        song("Sexy Boy", "Air", 298, ""),
    )
    .await;
    let found = json!({"data": [
        song("Sexy Boy", "Somebody Else", 298, "https://clips/other"),
        song("Sexy Boy (Live)", "Air", 420, "https://clips/live"),
        song("Sexy Boy", "Air", 298, ""),
        song("Sexy Boy", "Air", 297, "https://clips/search"),
    ]});
    answer(&server, "/search/track", found).await;
    let deezer = Deezer::new(client(), &server.uri());
    let mut wanted = ReleaseSong {
        disc: 1,
        number: 2,
        title: "Sexy Boy".into(),
        artist: "Air".into(),
        duration_ms: Some(298_000),
        recording_mbid: None,
        isrc: Some("FRZ119700491".into()),
    };
    assert_eq!(results(deezer.clip(&wanted).await), "https://clips/code");
    // The code is known, but has no clip.
    wanted.isrc = Some("FRZ119700492".into());
    assert_eq!(results(deezer.clip(&wanted).await), "https://clips/search");
    wanted.isrc = None;
    assert_eq!(results(deezer.clip(&wanted).await), "https://clips/search");
    wanted.title = "La femme d'argent".into();
    assert_eq!(deezer.clip(&wanted).await, Outcome::Empty);

    server.reset().await;
    Mock::given(path("/search/track"))
        .respond_with(ok(json!({"error": {"code": 600, "message": "wrong"}})))
        .mount(&server)
        .await;
    let answer = deezer.clip(&wanted).await;
    assert!(matches!(answer, Outcome::AccessError(_)), "{answer:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn discogs_finds_a_catalog_number_and_reads_the_pressing() {
    let server = MockServer::start().await;
    let hit = json!({"id": 7, "title": "Air (2) - Moon Safari", "year": "1998",
        "country": "France", "format": ["Vinyl", "LP"], "label": ["Virgin"], "catno": "V 2848"});
    answer(&server, "/database/search", json!({"results": [hit]})).await;
    let whole = json!({"id": 7, "title": "Moon Safari", "released": "1998-01-00",
        "country": "France", "artists": [{"id": 3, "name": "Air (2)"}],
        "formats": [{"name": "Vinyl", "descriptions": ["LP"]}],
        "labels": [{"name": "Virgin", "catno": "V 2848"}],
        "tracklist": [
            {"type_": "heading", "position": "", "title": "Side A"},
            {"type_": "track", "position": "A1", "title": "La femme d'argent", "duration": "7:08"},
            {"type_": "track", "position": "A2", "title": "Sexy Boy", "duration": ""}]});
    answer(&server, "/releases/7", whole).await;
    let discogs = Discogs::new(client(), &server.uri(), "secret");

    let Outcome::Results(found) = discogs.find_catalog_number("V 2848").await else {
        panic!("nothing found");
    };
    assert_eq!(found[0].artist, "Air");
    let edition = Some("Vinyl, LP · France · Virgin V 2848");
    assert_eq!(found[0].edition.as_deref(), edition);
    let Outcome::Results(release) = discogs.release("7").await else {
        panic!("no release");
    };
    assert_eq!(
        (release.artist_id.as_str(), release.release.tracks),
        ("3", Some(2))
    );
    assert_eq!(release.release.date.as_deref(), Some("1998-01"));
    let Outcome::Results(songs) = discogs.songs("7").await else {
        panic!("no songs");
    };
    assert_eq!((songs[0].number, songs[0].duration_ms), (1, Some(428_000)));
    assert_eq!((songs[1].number, songs[1].artist.as_str()), (2, "Air"));
    let sent = &server.received_requests().await.unwrap()[0];
    assert_eq!(sent.headers["authorization"], "Discogs token=secret");
}

#[tokio::test]
async fn playlist_publish_matches_paths_and_only_edits_its_own_copy() {
    use vibedigger::contracts::{Playlist, Published};
    let server = MockServer::start().await;
    let plex = Plex::new(
        client(),
        &server.uri(),
        "token",
        PathMapping {
            ours: "/local".into(),
            theirs: "/music".into(),
        },
    );
    answer(
        &server,
        "/",
        json!({"MediaContainer":{"machineIdentifier":"box"}}),
    )
    .await;
    answer(&server,"/library/sections",json!({"MediaContainer":{"Directory":[{"key":"1","type":"artist","Location":[{"path":"/music"}]}]}})).await;
    for (start, file, key) in [("0", "b", 2), ("1", "a", 1)] {
        Mock::given(path("/library/sections/1/all")).and(query_param("type","10")).and(query_param("X-Plex-Container-Start",start)).respond_with(ok(json!({"MediaContainer":{"size":1,"totalSize":2,"Metadata":[{"ratingKey":key.to_string(),"Media":[{"Part":[{"file":format!("/music/{file}")}]}]}]}}))).mount(&server).await;
    }
    let data = json!({"MediaContainer":{"Metadata":[{"guid":"unique","ratingKey":"7","playlistType":"audio","title":"Old","smart":false}]}});
    Mock::given(method("POST"))
        .and(path("/playlists"))
        .and(header("x-plex-token", "token"))
        .and(query_param(
            "uri",
            "server://box/com.plexapp.plugins.library/library/metadata/1,2",
        ))
        .and(query_param("title", "Local"))
        .respond_with(ok(data.clone()))
        .expect(1)
        .mount(&server)
        .await;
    answer(&server, "/playlists/7", data).await;
    answer(&server,"/playlists/7/items",json!({"MediaContainer":{"size":3,"Metadata":[{"ratingKey":"2","playlistItemID":22},{"ratingKey":"1","playlistItemID":11},{"ratingKey":"4","playlistItemID":44}]}})).await;
    for (verb, url) in [
        ("PUT", "/playlists/7"),
        ("PUT", "/playlists/7/items/11/move"),
        ("DELETE", "/playlists/7/items/44"),
    ] {
        Mock::given(method(verb))
            .and(path(url))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }
    let mut list = Playlist {
        name: "Local".into(),
        remote: None,
        paths: vec![
            LibraryPath::new("a").unwrap(),
            LibraryPath::new("b").unwrap(),
        ],
    };
    let Published::Created(remote) = plex.publish(&list).await.unwrap() else {
        panic!("no remote id")
    };
    list.remote = Some(remote);
    assert!(matches!(plex.publish(&list).await, Ok(Published::Synced)));
    list.remote = Some("7:box:different".into());
    assert!(plex.publish(&list).await.is_err());
    list.paths.push(LibraryPath::new("unindexed").unwrap());
    list.remote = None;
    assert!(plex.publish(&list).await.is_err());
}
