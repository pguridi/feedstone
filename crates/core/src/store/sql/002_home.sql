-- What Home, the feed list and the settings need.

ALTER TABLE feed ADD COLUMN site TEXT;
ALTER TABLE article_content ADD COLUMN is_excerpt INTEGER NOT NULL DEFAULT 0;
ALTER TABLE fetch_state ADD COLUMN last_error TEXT;

-- For what is read of all items of a feed: the unread count and the site-wide tags.
CREATE INDEX item_by_feed ON item (feed_id, article_id);

-- Facts about the user. A row that comes back from a deletion starts empty, except when the user
-- undoes the deletion itself.

ALTER TABLE subscription ADD COLUMN important INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item_state ADD COLUMN done_at TEXT;
ALTER TABLE item_state ADD COLUMN saved_at TEXT;
CREATE INDEX saved_article ON item_state (article_id) WHERE saved_at IS NOT NULL;

-- The daily set of each day, as the user's local date. A set is complete in itself: what is
-- unfinished is copied from the day before. So a wrong clock cannot change the set of another day.
-- No row is ever cleaned up: old ones tell that an article was picked before, and after a wrong
-- clock no date is surely old.
CREATE TABLE daily_pick (
    id         BLOB PRIMARY KEY,
    article_id BLOB NOT NULL REFERENCES article (id),
    day        TEXT NOT NULL,
    -- The day of the set that had it first.
    first_day  TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT,
    UNIQUE (article_id, day)
) STRICT;
CREATE INDEX daily_pick_by_day ON daily_pick (day);

-- The days whose first refresh has ended. After that only the user adds to the set.
CREATE TABLE closed_day (
    id         BLOB PRIMARY KEY,
    day        TEXT NOT NULL UNIQUE,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- All settings as one JSON value. A single row.
CREATE TABLE setting (
    id         BLOB PRIMARY KEY,
    only_row   INTEGER NOT NULL UNIQUE DEFAULT 1 CHECK (only_row = 1),
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- An article as shown in a list. A migration that rebuilds one of its tables must drop it first.
CREATE VIEW article_card AS
SELECT
    article.id,
    title,
    coalesce(
        site_name,
        -- The newest item is the one its feed uses now.
        (SELECT feed.title FROM item JOIN feed ON feed.id = feed_id
         WHERE item.article_id = article.id
         ORDER BY item.id DESC
         LIMIT 1)
    ) AS site,
    (SELECT name FROM article_author
     WHERE article_author.article_id = article.id
     ORDER BY position
     LIMIT 1) AS author,
    sort_date,
    first_seen,
    read_at IS NOT NULL AS read,
    done_at IS NOT NULL AS done,
    saved_at IS NOT NULL AS saved,
    done_at IS NULL AND EXISTS (
        SELECT 1 FROM item JOIN subscription USING (feed_id)
        WHERE item.article_id = article.id AND subscription.deleted_at IS NULL
    ) AS on_home,
    EXISTS (
        SELECT 1 FROM item JOIN subscription USING (feed_id)
        WHERE item.article_id = article.id AND subscription.deleted_at IS NULL AND important
    ) AS important
FROM article
LEFT JOIN item_state ON item_state.article_id = article.id AND item_state.deleted_at IS NULL;
