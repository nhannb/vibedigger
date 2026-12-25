-- What a library task would change, for looking at before it is done.
CREATE TABLE plan (
    id          INTEGER PRIMARY KEY,
    task        TEXT NOT NULL CHECK (task IN ('rename', 'retag', 'duplicates', 'merge')),
    state       TEXT NOT NULL CHECK (state IN ('making', 'ready', 'applying', 'done', 'undone')),
    -- Why it could not be made, or what is not in it.
    note        TEXT,
    created_at  INTEGER NOT NULL,
    applied_at  INTEGER
) STRICT;
CREATE INDEX plan_task ON plan (task);

CREATE TABLE plan_change (
    id          INTEGER PRIMARY KEY,
    plan_id     INTEGER NOT NULL REFERENCES plan (id) ON DELETE CASCADE,
    -- The file as it was then. One that changed since is left alone.
    file_id     INTEGER NOT NULL,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    mtime_ns    INTEGER NOT NULL,
    -- Its new name, relative to the music folder.
    to_path     TEXT,
    -- The song that it is moved from and to.
    old_track   INTEGER,
    new_track   INTEGER,
    -- A JSON list of [name, what the file says, what it should say].
    tags        TEXT,
    -- For a surplus copy: the file that stays.
    keeps       TEXT,
    note        TEXT,
    is_chosen   INTEGER NOT NULL CHECK (is_chosen IN (0, 1)),
    state       TEXT NOT NULL DEFAULT 'planned' CHECK (state IN ('planned', 'done', 'skipped')),
    error       TEXT
) STRICT;
CREATE INDEX plan_change_plan ON plan_change (plan_id, id);
