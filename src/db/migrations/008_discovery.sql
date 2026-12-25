-- Who sounds like the artists that the user plays. Read about once a month.
CREATE TABLE similar_seed (
    name_key   TEXT PRIMARY KEY,
    -- Empty when no provider knows the name.
    mbid       TEXT,
    -- A JSON list of [name, MusicBrainz id, score], the most similar first.
    artists    TEXT NOT NULL,
    checked_at INTEGER NOT NULL
) STRICT;
CREATE INDEX album_release_date ON album (release_date) WHERE is_target = 1;
