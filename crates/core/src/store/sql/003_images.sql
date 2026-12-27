-- Local only: never synced. The images are files, named after their key.

CREATE TABLE image_cache (
    -- The SHA-256 of the address.
    key        BLOB PRIMARY KEY,
    fetched_at TEXT NOT NULL
) STRICT;

-- Which articles use an image, so that those of kept articles stay.
CREATE TABLE image_use (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    key        BLOB NOT NULL REFERENCES image_cache (key) ON DELETE CASCADE,
    PRIMARY KEY (article_id, key)
) STRICT, WITHOUT ROWID;
CREATE INDEX image_use_by_key ON image_use (key);
