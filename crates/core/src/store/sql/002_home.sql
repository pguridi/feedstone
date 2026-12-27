-- What Home, the feed list and the settings need.

ALTER TABLE feed ADD COLUMN site TEXT;
ALTER TABLE article_content ADD COLUMN is_excerpt INTEGER NOT NULL DEFAULT 0;
ALTER TABLE fetch_state ADD COLUMN last_error TEXT;

-- Facts about the user. A row that comes back from a deletion starts empty, except when the user
-- undoes the deletion itself.

ALTER TABLE subscription ADD COLUMN important INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item_state ADD COLUMN done_at TEXT;
ALTER TABLE item_state ADD COLUMN saved_at TEXT;
CREATE INDEX saved_article ON item_state (article_id) WHERE saved_at IS NOT NULL;

-- The day of the current daily set, as the user's local date. A single row.
CREATE TABLE daily_set (
    id         BLOB PRIMARY KEY,
    only_row   INTEGER NOT NULL UNIQUE DEFAULT 1 CHECK (only_row = 1),
    day        TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- Every article that was ever picked, so that none is picked twice. The latest days are the
-- daily set.
CREATE TABLE daily_pick (
    id         BLOB PRIMARY KEY,
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id),
    day        TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;
CREATE INDEX daily_pick_by_day ON daily_pick (day);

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
    read_at IS NOT NULL AS read,
    done_at IS NOT NULL AS done,
    saved_at IS NOT NULL AS saved,
    -- The day it was picked for Priority, if it was.
    daily_pick.day AS picked_on,
    done_at IS NULL AND EXISTS (
        SELECT 1 FROM item JOIN subscription USING (feed_id)
        WHERE item.article_id = article.id AND subscription.deleted_at IS NULL
    ) AS on_home
FROM article
LEFT JOIN item_state ON item_state.article_id = article.id AND item_state.deleted_at IS NULL
LEFT JOIN daily_pick ON daily_pick.article_id = article.id AND daily_pick.deleted_at IS NULL;
