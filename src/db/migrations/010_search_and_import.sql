-- The user opened this release from a search. It stays, also when the artist's
-- list does not have it.
ALTER TABLE album ADD COLUMN is_added INTEGER NOT NULL DEFAULT 0 CHECK (is_added IN (0, 1));

-- A file from the import folder goes through the same steps as a download. The
-- original, relative to that folder, stays there until the import is done.
ALTER TABLE download ADD COLUMN import_path TEXT;
ALTER TABLE download ADD COLUMN import_size INTEGER;
ALTER TABLE download ADD COLUMN import_mtime_ns INTEGER;
CREATE INDEX download_import ON download (import_path) WHERE import_path IS NOT NULL;
ALTER TABLE quarantine ADD COLUMN import_path TEXT;
ALTER TABLE quarantine ADD COLUMN import_size INTEGER;
ALTER TABLE quarantine ADD COLUMN import_mtime_ns INTEGER;

-- What lies in the import folder, one row for what seems to be one album.
CREATE TABLE import_album (
    id           INTEGER PRIMARY KEY,
    -- Relative to the import folder, without the folders of single discs.
    folder       TEXT NOT NULL,
    -- Tells albums in one folder apart.
    title_key    TEXT NOT NULL,
    -- What the tags or the folder say.
    artist       TEXT,
    title        TEXT,
    -- The proposed or picked release with its songs, as JSON.
    match        TEXT,
    -- Other releases that it could be, as JSON.
    others       TEXT,
    -- The user picked the release or a song, so no new proposal replaces it.
    is_corrected INTEGER NOT NULL DEFAULT 0 CHECK (is_corrected IN (0, 1)),
    -- Empty until a match was looked for.
    looked_at    INTEGER,
    error        TEXT,
    UNIQUE (folder, title_key)
) STRICT;

CREATE TABLE import_file (
    id              INTEGER PRIMARY KEY,
    import_album_id INTEGER NOT NULL REFERENCES import_album (id) ON DELETE CASCADE,
    path            TEXT NOT NULL UNIQUE,
    size            INTEGER NOT NULL,
    mtime_ns        INTEGER NOT NULL,
    title           TEXT,
    disc            INTEGER,
    number          INTEGER,
    duration_ms     INTEGER,
    format          TEXT,
    bitrate         INTEGER,
    sample_rate     INTEGER,
    bit_depth       INTEGER,
    read_error      TEXT,
    -- Which song of the match it is, from 0.
    song            INTEGER
) STRICT;
CREATE INDEX import_file_album ON import_file (import_album_id);
