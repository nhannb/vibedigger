-- The folder that an album's files are kept in, and what their tags say there.
-- A new file takes these, whatever the services say by then.
CREATE TABLE album_folder (
    id           INTEGER PRIMARY KEY,
    -- Relative to the music folder.
    path         TEXT NOT NULL UNIQUE,
    -- NULL until read from the files. The others mean nothing before that.
    album        TEXT,
    album_artist TEXT,
    year         TEXT,
    -- The MusicBrainz release ID, or NULL for none.
    release_mbid TEXT
) STRICT;
CREATE UNIQUE INDEX album_folder_release ON album_folder (release_mbid)
    WHERE release_mbid IS NOT NULL;

-- Editions in one folder share it.
ALTER TABLE album ADD COLUMN folder_id INTEGER REFERENCES album_folder (id) ON DELETE SET NULL;
CREATE INDEX album_folder_id ON album (folder_id) WHERE folder_id IS NOT NULL;

ALTER TABLE plan_change ADD COLUMN kind TEXT NOT NULL DEFAULT 'song'
    CHECK (kind IN ('song', 'picture'));
-- A change that cannot be made, and so cannot be ticked.
ALTER TABLE plan_change ADD COLUMN is_blocked INTEGER NOT NULL DEFAULT 0;
-- Changes of one stored folder are ticked together.
ALTER TABLE plan_change ADD COLUMN folder_id INTEGER;
-- Where the folder is, and where the change takes it.
ALTER TABLE plan_change ADD COLUMN folder_from TEXT;
ALTER TABLE plan_change ADD COLUMN folder_to TEXT;
ALTER TABLE recycled ADD COLUMN kind TEXT NOT NULL DEFAULT 'song'
    CHECK (kind IN ('song', 'picture'));
