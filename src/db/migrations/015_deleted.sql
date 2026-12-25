-- When the user deleted the song. "Get missing songs" then leaves it out.
ALTER TABLE track ADD COLUMN deleted_at INTEGER;
CREATE INDEX track_deleted ON track (song_id) WHERE deleted_at IS NOT NULL;
