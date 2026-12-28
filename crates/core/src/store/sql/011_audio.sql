-- The episode of an entry, when it has one. The address may hold a secret, such as the token of
-- somebody who pays for a podcast.
ALTER TABLE item ADD COLUMN audio TEXT;
-- How long the feed says that it is.
ALTER TABLE item ADD COLUMN audio_seconds INTEGER;

-- How far the user heard the episode of an article. Once for a story: that of its lead.
CREATE TABLE listening (
    id         BLOB PRIMARY KEY,
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id),
    seconds    INTEGER NOT NULL,
    -- When the user was there. Of two positions the later one counts.
    heard_at   TEXT NOT NULL,
    -- When this row changed, also because stories came together. A sync asks for it.
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- Nobody stored the episodes of the feeds that are there, and a site does not send again what did not
-- change. So every feed is read in full once.
UPDATE fetch_state SET etag = NULL, last_modified = NULL;
