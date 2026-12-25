-- Torrents that this app added, and what became of them.
CREATE TABLE torrent (
    id          INTEGER PRIMARY KEY,
    album_id    INTEGER REFERENCES album (id) ON DELETE SET NULL,
    -- Names it in the torrent program, which has torrents of the user too.
    label       TEXT NOT NULL UNIQUE,
    -- The offer that it came from.
    offer_id    TEXT NOT NULL,
    title       TEXT NOT NULL,
    indexer     TEXT NOT NULL,
    link        TEXT NOT NULL,
    hash        TEXT,
    -- "leaving" ones are to be removed there, and "gone" ones are.
    state       TEXT NOT NULL CHECK (state IN ('adding', 'loading', 'running', 'leaving', 'gone')),
    is_started  INTEGER NOT NULL DEFAULT 0 CHECK (is_started IN (0, 1)),
    done_bytes  INTEGER NOT NULL DEFAULT 0,
    -- When it last got on.
    changed_at  INTEGER NOT NULL,
    -- When every wanted file was there. It is shared for a while after that.
    finished_at INTEGER,
    -- Why it was of no use.
    error       TEXT,
    created_at  INTEGER NOT NULL
) STRICT;
CREATE INDEX torrent_album ON torrent (album_id);
CREATE INDEX torrent_open ON torrent (id) WHERE state != 'gone';

-- The songs that a torrent was tried for.
CREATE TABLE torrent_song (
    download_id INTEGER NOT NULL REFERENCES download (id) ON DELETE CASCADE,
    torrent_id  INTEGER NOT NULL REFERENCES torrent (id) ON DELETE CASCADE,
    state       TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'taken', 'failed')),
    -- The song's file in the torrent.
    path        TEXT,
    PRIMARY KEY (download_id, torrent_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX torrent_song_torrent ON torrent_song (torrent_id);

-- Whether the song is looked for among torrents, after nobody shared it.
ALTER TABLE download ADD COLUMN uses_torrents INTEGER NOT NULL DEFAULT 0
    CHECK (uses_torrents IN (0, 1));
