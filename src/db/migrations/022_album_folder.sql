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

-- Automatic Correct tags now gives the other editions in a folder the values of
-- the main one, so it is turned off again, and Library care says so.
INSERT OR REPLACE INTO setting (key, value)
SELECT 'notice.automatic_off', '1' FROM setting
WHERE key = 'preferences'
  AND CASE WHEN json_valid(value) THEN value ->> '$.automatic.retag' END;
UPDATE setting SET value = json_replace(value, '$.automatic.retag', json('false'))
WHERE key = 'preferences' AND CASE WHEN json_valid(value) THEN 1 ELSE 0 END;

-- A list made before this entry knows nothing of stored folders: applying it
-- would leave pictures behind and folders stored where nothing is.
-- Plans that could still be applied. Those that moved a file stay, to be undone.
CREATE TEMP TABLE stopped AS
SELECT id, EXISTS (SELECT 1 FROM file_op
                   WHERE batch = plan.id AND file_op.state IN ('done', 'planned')) AS has_moved
FROM plan WHERE state IN ('making', 'ready', 'applying');

-- A move that happened, but was not yet noted on its change.
UPDATE plan_change SET state = 'done'
WHERE state = 'planned'
  AND plan_id IN (SELECT id FROM stopped WHERE has_moved)
  -- The moves are read once. Looking through them for each change would take
  -- minutes with a large plan.
  AND (plan_id, file_id) IN (SELECT batch, file_id FROM file_op
                             WHERE batch IN (SELECT id FROM stopped) AND state = 'done');
UPDATE plan_change SET state = 'skipped', error = 'The upgrade stopped this plan'
WHERE state = 'planned' AND plan_id IN (SELECT id FROM stopped WHERE has_moved);
-- The 30 days for Undo start now.
UPDATE plan SET state = 'done', applied_at = unixepoch()
WHERE id IN (SELECT id FROM stopped WHERE has_moved);

-- The others go. Foreign keys are off, so nothing is deleted along with them,
-- and a new plan can get the same number.
UPDATE file_op SET batch = NULL WHERE batch IN (SELECT id FROM stopped WHERE NOT has_moved);
DELETE FROM plan_change WHERE plan_id IN (SELECT id FROM stopped WHERE NOT has_moved);
DELETE FROM plan WHERE id IN (SELECT id FROM stopped WHERE NOT has_moved);
DROP TABLE stopped;
