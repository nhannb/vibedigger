-- For the albums that were added last.
CREATE INDEX file_added ON file (added_at, id) WHERE track_id IS NOT NULL;
