-- Re-read likely guest credits once. Only the tags can tell whether an
-- explicit album artist was present. Do not rename files or rewrite tags.
UPDATE file SET mtime_ns = -1
WHERE track_id IN (
    SELECT track.id FROM track
    JOIN album ON album.id = track.album_id
    JOIN artist ON artist.id = album.artist_id
    WHERE artist.name = track.artist_credit
      AND (' ' || artist.name_key || ' ' LIKE '% feat %'
        OR ' ' || artist.name_key || ' ' LIKE '% ft %'
        OR ' ' || artist.name_key || ' ' LIKE '% featuring %')
);
