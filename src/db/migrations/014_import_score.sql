-- How sure the proposed release is, from 0 to 100. Empty once the user chose.
ALTER TABLE import_album ADD COLUMN score INTEGER;
