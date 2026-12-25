-- Biographies can now be in other languages, so look again where there is none.
UPDATE artist SET about_checked_at = NULL WHERE about IS NULL;
