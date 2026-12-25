-- Songs to look for until they are found.
CREATE TABLE wanted (
    track_id    INTEGER PRIMARY KEY REFERENCES track (id) ON DELETE CASCADE,
    added_at    INTEGER NOT NULL,
    next_try_at INTEGER NOT NULL,
    tries       INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX wanted_next ON wanted (next_try_at);

-- One try to get one song. Each step is saved, so a restart goes on with it.
CREATE TABLE download (
    id               INTEGER PRIMARY KEY,
    track_id         INTEGER REFERENCES track (id) ON DELETE SET NULL,
    -- For showing it after the track is gone.
    title            TEXT NOT NULL,
    artist           TEXT NOT NULL,
    reason           TEXT NOT NULL CHECK (reason IN ('missing', 'upgrade', 'manual')),
    state            TEXT NOT NULL CHECK (state IN
        ('queued', 'searching', 'choosing', 'transferring', 'checking', 'importing',
         'done', 'quarantined', 'failed', 'cancelled')),
    -- The user picks the file, so no other one may be tried after it.
    is_picked        INTEGER NOT NULL DEFAULT 0 CHECK (is_picked IN (0, 1)),
    -- The running search, so that it can be removed after a restart.
    search_id        TEXT,
    -- What the search found, as JSON, the best first.
    candidates       TEXT,
    -- The candidate being tried, from 0.
    place            INTEGER NOT NULL DEFAULT 0,
    -- When the file was asked for, and the transfer that came of it.
    asked_at         INTEGER,
    transfer_id      TEXT,
    size             INTEGER,
    done_bytes       INTEGER NOT NULL DEFAULT 0,
    -- The place in the other side's queue.
    queue_place      INTEGER,
    -- The finished file, relative to the work folder.
    held_path        TEXT,
    -- The file that this one should replace.
    existing_file_id INTEGER REFERENCES file (id) ON DELETE SET NULL,
    error            TEXT,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL
) STRICT;
CREATE INDEX download_updated ON download (updated_at);
CREATE INDEX download_existing ON download (existing_file_id) WHERE existing_file_id IS NOT NULL;
CREATE INDEX download_track ON download (track_id);
-- A song is never fetched twice at once.
CREATE UNIQUE INDEX download_active ON download (track_id)
    WHERE state IN ('queued', 'searching', 'choosing', 'transferring', 'checking', 'importing');
