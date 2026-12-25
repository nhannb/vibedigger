-- SQLite can drop neither a UNIQUE column nor a UNIQUE rule, so both tables
-- are copied. Foreign keys are off while migrations run.

CREATE TABLE new_artist (
    id                  INTEGER PRIMARY KEY,
    name                TEXT NOT NULL,
    name_key            TEXT NOT NULL,
    mbid                TEXT UNIQUE,
    followed            INTEGER NOT NULL DEFAULT 0 CHECK (followed IN (0, 1)),
    image_url           TEXT,
    -- A JSON list of names.
    genres              TEXT,
    about               TEXT,
    about_checked_at    INTEGER,
    -- The provider whose list is the base. The others only fill its gaps.
    releases_source     TEXT,
    releases_checked_at INTEGER,
    -- What went wrong the last time, even if a part was read.
    releases_error      TEXT
) STRICT;
INSERT INTO new_artist (id, name, name_key, mbid, followed, about, about_checked_at)
    SELECT id, name, name_key, mbid, followed, about, about_checked_at FROM artist;
DROP TABLE artist;
ALTER TABLE new_artist RENAME TO artist;
CREATE INDEX artist_name ON artist (name_key);
CREATE INDEX artist_followed ON artist (releases_checked_at) WHERE followed = 1;

-- Who the artist is at each provider.
CREATE TABLE artist_match (
    artist_id INTEGER NOT NULL REFERENCES artist (id) ON DELETE CASCADE,
    source    TEXT NOT NULL,
    -- Empty when the user said that this provider does not have the artist.
    source_id TEXT,
    basis     TEXT NOT NULL CHECK (basis IN ('linked', 'name', 'user')),
    PRIMARY KEY (artist_id, source)
) STRICT, WITHOUT ROWID;

CREATE TABLE new_album (
    id               INTEGER PRIMARY KEY,
    artist_id        INTEGER NOT NULL REFERENCES artist (id) ON DELETE CASCADE,
    -- Editions of one album share this: the id of one of them.
    family_id        INTEGER REFERENCES album (id) ON DELETE SET NULL,
    title            TEXT NOT NULL,
    title_key        TEXT NOT NULL,
    kind             TEXT NOT NULL CHECK (kind IN ('album', 'ep', 'single', 'compilation')),
    release_date     TEXT,
    track_count      INTEGER,
    explicit         INTEGER CHECK (explicit IN (0, 1)),
    cover_url        TEXT,
    -- A JSON list such as ["Live"]. Empty for a studio release.
    also             TEXT,
    -- The provider this release was read from, and its id there.
    source           TEXT,
    source_id        TEXT,
    songs_checked_at INTEGER,
    -- The edition of the family that downloads should complete.
    is_target        INTEGER NOT NULL DEFAULT 0 CHECK (is_target IN (0, 1)),
    -- The user picked this edition, so nothing may change it.
    edition_locked   INTEGER NOT NULL DEFAULT 0 CHECK (edition_locked IN (0, 1)),
    -- The user wants this release even where its songs are owned elsewhere.
    allow_copies     INTEGER NOT NULL DEFAULT 0 CHECK (allow_copies IN (0, 1)),
    -- Two artists can both list the album they made together.
    UNIQUE (artist_id, source, source_id)
) STRICT;
INSERT INTO new_album (id, artist_id, family_id, title, title_key, kind, release_date, track_count,
                       source, source_id, is_target, edition_locked, allow_copies)
    SELECT id, artist_id, family_id, title, title_key, kind, release_date, track_count,
           source, source_id, is_target, edition_locked, allow_copies FROM album;
DROP TABLE album;
ALTER TABLE new_album RENAME TO album;
CREATE INDEX album_family ON album (family_id);
CREATE INDEX album_title ON album (title_key);
CREATE UNIQUE INDEX album_one_target ON album (family_id) WHERE is_target = 1;
