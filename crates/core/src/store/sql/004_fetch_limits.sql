-- Local only: never synced.

-- The site that the feed's link redirects to, when that is another one.
ALTER TABLE fetch_state ADD COLUMN moved_to TEXT;

-- What each feed brought in the last day, to limit it. Older rows are removed as new ones come.
CREATE TABLE recent_content (
    feed_id    BLOB NOT NULL REFERENCES feed (id) ON DELETE CASCADE,
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    saved_at   TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    PRIMARY KEY (feed_id, article_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX recent_content_by_time ON recent_content (feed_id, saved_at, bytes);
