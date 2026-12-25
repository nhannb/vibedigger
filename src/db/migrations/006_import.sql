ALTER TABLE artist ADD COLUMN aliases TEXT;

-- What the check of the finished file said.
ALTER TABLE download ADD COLUMN verify_state TEXT
    CHECK (verify_state IN ('verified', 'unverified'));
ALTER TABLE download ADD COLUMN verify_reason TEXT;

-- Every move of a file, written down before it happens. After a crash the app
-- finishes or drops the planned ones. Paths start with "music/" or "work/".
CREATE TABLE file_op (
    id          INTEGER PRIMARY KEY,
    -- Moves that belong together, for undoing them together.
    batch       INTEGER,
    kind        TEXT NOT NULL CHECK (kind IN
        ('import', 'quarantine', 'recycle', 'restore', 'rename')),
    from_path   TEXT NOT NULL,
    to_path     TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('planned', 'done', 'dropped', 'undone')),
    file_id     INTEGER,
    track_id    INTEGER,
    download_id INTEGER,
    -- Why, for the quarantine and the recycle bin.
    reason      TEXT,
    created_at  INTEGER NOT NULL
) STRICT;
CREATE INDEX file_op_planned ON file_op (id) WHERE state = 'planned';
CREATE INDEX file_op_download ON file_op (download_id) WHERE download_id IS NOT NULL;
CREATE INDEX file_op_batch ON file_op (batch) WHERE batch IS NOT NULL;

-- Downloads that failed their check.
CREATE TABLE quarantine (
    id          INTEGER PRIMARY KEY,
    track_id    INTEGER REFERENCES track (id) ON DELETE SET NULL,
    title       TEXT NOT NULL,
    artist      TEXT NOT NULL,
    -- Relative to the work folder.
    path        TEXT NOT NULL UNIQUE,
    -- Who shared it, and under which name.
    source      TEXT,
    size        INTEGER NOT NULL,
    reason      TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

-- Library files that were replaced or removed.
CREATE TABLE recycled (
    id            INTEGER PRIMARY KEY,
    track_id      INTEGER REFERENCES track (id) ON DELETE SET NULL,
    -- Relative to the work folder.
    path          TEXT NOT NULL UNIQUE,
    -- Where it was, relative to the music folder.
    original_path TEXT NOT NULL,
    size          INTEGER NOT NULL,
    format        TEXT,
    bitrate       INTEGER,
    reason        TEXT NOT NULL,
    created_at    INTEGER NOT NULL
) STRICT;

-- Music folders that the media server was not told about yet.
CREATE TABLE changed_folder (
    path       TEXT PRIMARY KEY,
    changed_at INTEGER NOT NULL
) STRICT;
