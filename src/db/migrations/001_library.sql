-- Times are Unix seconds in UTC. Lengths are milliseconds.

CREATE TABLE artist (
    id               INTEGER PRIMARY KEY,
    name             TEXT NOT NULL,
    name_key         TEXT NOT NULL,
    mbid             TEXT UNIQUE,
    deezer_id        TEXT UNIQUE,
    itunes_id        TEXT UNIQUE,
    followed         INTEGER NOT NULL DEFAULT 0 CHECK (followed IN (0, 1)),
    about            TEXT,
    about_checked_at INTEGER
) STRICT;
-- Not unique: two artists can share a name.
CREATE INDEX artist_name ON artist (name_key);

CREATE TABLE album (
    id             INTEGER PRIMARY KEY,
    artist_id      INTEGER NOT NULL REFERENCES artist (id) ON DELETE CASCADE,
    -- Editions of one album share this: the id of one of them.
    family_id      INTEGER REFERENCES album (id) ON DELETE SET NULL,
    title          TEXT NOT NULL,
    title_key      TEXT NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('album', 'ep', 'single', 'compilation')),
    release_date   TEXT,
    track_count    INTEGER,
    -- The provider this release was read from, and its id there.
    source         TEXT,
    source_id      TEXT,
    -- The edition of the family that downloads should complete.
    is_target      INTEGER NOT NULL DEFAULT 0 CHECK (is_target IN (0, 1)),
    -- The user picked this edition, so nothing may change it.
    edition_locked INTEGER NOT NULL DEFAULT 0 CHECK (edition_locked IN (0, 1)),
    -- The user wants this release even where its songs are owned elsewhere.
    allow_copies   INTEGER NOT NULL DEFAULT 0 CHECK (allow_copies IN (0, 1)),
    UNIQUE (source, source_id)
) STRICT;
CREATE INDEX album_artist ON album (artist_id, release_date);
CREATE INDEX album_family ON album (family_id);
CREATE UNIQUE INDEX album_one_target ON album (family_id) WHERE is_target = 1;

CREATE TABLE track (
    id              INTEGER PRIMARY KEY,
    album_id        INTEGER NOT NULL REFERENCES album (id) ON DELETE CASCADE,
    -- The same song on several releases shares this: the id of one of them.
    song_id         INTEGER REFERENCES track (id) ON DELETE SET NULL,
    artist_credit   TEXT NOT NULL,
    title           TEXT NOT NULL,
    disc            INTEGER NOT NULL DEFAULT 1,
    number          INTEGER,
    duration_ms     INTEGER,
    recording_mbid  TEXT,
    isrc            TEXT,
    -- The last upgrade attempt, and the file it tried to better.
    attempt_at      INTEGER,
    attempt_count   INTEGER NOT NULL DEFAULT 0,
    attempt_file_id INTEGER REFERENCES file (id) ON DELETE SET NULL
) STRICT;
CREATE INDEX track_album ON track (album_id, disc, number);
CREATE INDEX track_song ON track (song_id);
CREATE INDEX track_recording ON track (recording_mbid) WHERE recording_mbid IS NOT NULL;
CREATE INDEX track_isrc ON track (isrc) WHERE isrc IS NOT NULL;
CREATE INDEX track_attempt_file ON track (attempt_file_id) WHERE attempt_file_id IS NOT NULL;

CREATE TABLE file (
    id            INTEGER PRIMARY KEY,
    -- Empty until the file is matched to a track.
    track_id      INTEGER REFERENCES track (id) ON DELETE SET NULL,
    -- Relative to the music folder.
    path          TEXT NOT NULL UNIQUE,
    size          INTEGER NOT NULL,
    mtime         INTEGER NOT NULL,
    format        TEXT,
    bitrate       INTEGER,
    sample_rate   INTEGER,
    bit_depth     INTEGER,
    duration_ms   INTEGER,
    verify_state  TEXT NOT NULL DEFAULT 'unchecked'
        CHECK (verify_state IN ('unchecked', 'verified', 'unverified', 'failed')),
    verify_reason TEXT,
    added_at      INTEGER NOT NULL,
    missing_since INTEGER
) STRICT;
CREATE INDEX file_track ON file (track_id);

CREATE TABLE job_run (
    job         TEXT PRIMARY KEY,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    result      TEXT
) STRICT;

CREATE TABLE setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
