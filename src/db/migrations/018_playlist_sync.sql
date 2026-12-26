-- The remote identity survives disabling sync. Copies start disconnected.
ALTER TABLE playlist ADD COLUMN sync INTEGER NOT NULL DEFAULT 0;
ALTER TABLE playlist ADD COLUMN remote TEXT;
ALTER TABLE playlist ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE playlist ADD COLUMN sync_after INTEGER NOT NULL DEFAULT 0;
ALTER TABLE playlist ADD COLUMN synced_at INTEGER;
ALTER TABLE playlist ADD COLUMN sync_error TEXT;

CREATE TRIGGER playlist_edited AFTER UPDATE OF name,sync ON playlist
BEGIN
    UPDATE playlist SET revision=revision+1,sync_after=0,sync_error=NULL WHERE id=NEW.id;
END;
CREATE TRIGGER playlist_added AFTER INSERT ON playlist_song
BEGIN
    UPDATE playlist SET revision=revision+1,sync_after=0,sync_error=NULL WHERE id=NEW.playlist_id AND sync;
END;
CREATE TRIGGER playlist_removed AFTER DELETE ON playlist_song
BEGIN
    UPDATE playlist SET revision=revision+1,sync_after=0,sync_error=NULL WHERE id=OLD.playlist_id AND sync;
END;
CREATE TRIGGER playlist_moved AFTER UPDATE OF position ON playlist_song
BEGIN
    UPDATE playlist SET revision=revision+1,sync_after=0,sync_error=NULL WHERE id=NEW.playlist_id AND sync;
END;
CREATE TRIGGER playlist_scan AFTER UPDATE OF finished_at ON job_run
WHEN NEW.job='scan' AND NEW.finished_at IS NOT NULL
BEGIN
    UPDATE playlist SET revision=revision+1,sync_after=0,sync_error=NULL WHERE sync;
END;
