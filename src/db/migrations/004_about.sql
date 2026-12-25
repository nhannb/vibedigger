-- Who wrote the text, and where it can be read in full.
ALTER TABLE artist ADD COLUMN about_source TEXT;
ALTER TABLE artist ADD COLUMN about_url TEXT;

CREATE TABLE similar_artist (
    artist_id INTEGER NOT NULL REFERENCES artist (id) ON DELETE CASCADE,
    -- From 0, the most similar.
    place     INTEGER NOT NULL,
    name      TEXT NOT NULL,
    name_key  TEXT NOT NULL,
    mbid      TEXT,
    -- From 0 to 1.
    score     REAL NOT NULL,
    PRIMARY KEY (artist_id, place)
) STRICT, WITHOUT ROWID;
