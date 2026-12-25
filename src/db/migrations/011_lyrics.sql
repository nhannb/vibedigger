-- What came of looking for a song's lyrics. The lyrics are files beside the
-- song, and not here.
CREATE TABLE lyrics (
    track_id   INTEGER PRIMARY KEY REFERENCES track (id) ON DELETE CASCADE,
    state      TEXT NOT NULL CHECK (state IN ('wanted', 'found', 'instrumental', 'none')),
    -- When the services were last asked, also if they did not answer.
    checked_at INTEGER,
    tries      INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX lyrics_open ON lyrics (checked_at) WHERE state IN ('wanted', 'none');

-- One more task. SQLite cannot change a rule, so the table is copied. Foreign
-- keys are off while migrations run.
CREATE TABLE new_plan (
    id          INTEGER PRIMARY KEY,
    task        TEXT NOT NULL
        CHECK (task IN ('rename', 'retag', 'duplicates', 'merge', 'lyrics')),
    state       TEXT NOT NULL CHECK (state IN ('making', 'ready', 'applying', 'done', 'undone')),
    -- Why it could not be made, or what is not in it.
    note        TEXT,
    created_at  INTEGER NOT NULL,
    applied_at  INTEGER
) STRICT;
INSERT INTO new_plan (id, task, state, note, created_at, applied_at)
    SELECT id, task, state, note, created_at, applied_at FROM plan;
DROP TABLE plan;
ALTER TABLE new_plan RENAME TO plan;
CREATE INDEX plan_task ON plan (task);
