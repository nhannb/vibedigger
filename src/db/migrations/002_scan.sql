-- Nanoseconds. Two files of one size are often written within a second, and
-- the scan tells a moved file by its size and time.
ALTER TABLE file RENAME COLUMN mtime TO mtime_ns;

-- Why the file could not be read. Empty for a readable file.
ALTER TABLE file ADD COLUMN read_error TEXT;

CREATE INDEX file_missing ON file (path) WHERE missing_since IS NOT NULL;
CREATE INDEX file_unreadable ON file (path) WHERE read_error IS NOT NULL;
CREATE INDEX album_title ON album (title_key);
