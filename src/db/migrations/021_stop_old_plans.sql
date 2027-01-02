-- The upgrade to "one album, one folder": nothing that was set or listed before
-- it may move or retag a file by itself.

-- Library care says so, if one of the four tasks was on. CASE keeps the JSON
-- functions away from settings that cannot be read, which count as all off.
INSERT OR REPLACE INTO setting (key, value)
SELECT 'notice.automatic_off', '1' FROM setting
WHERE key = 'preferences'
  AND CASE WHEN json_valid(value) THEN
        coalesce(value ->> '$.automatic.merge', 0)
        OR coalesce(value ->> '$.automatic.duplicates', 0)
        OR coalesce(value ->> '$.automatic.retag', 0)
        OR coalesce(value ->> '$.automatic.rename', 0)
      END;

-- Only what is there is replaced: a missing one is off already.
UPDATE setting SET value = json_replace(value,
    '$.automatic.merge', json('false'),
    '$.automatic.duplicates', json('false'),
    '$.automatic.retag', json('false'),
    '$.automatic.rename', json('false'))
WHERE key = 'preferences' AND CASE WHEN json_valid(value) THEN 1 ELSE 0 END;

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
