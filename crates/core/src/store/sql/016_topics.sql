-- What the user wants to read about. kind is 'topic', and value its ID from the list of the app. One that was
-- removed keeps its row, so that this can be synced.
CREATE TABLE interest (
    id         BLOB PRIMARY KEY,
    kind       TEXT NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT,
    UNIQUE (kind, value)
) STRICT;

-- The topic that the user gave a feed. Null: as the catalogue says. 'none': no topic. Otherwise a topic's ID.
ALTER TABLE subscription ADD COLUMN topic TEXT;
-- When it was chosen. One from before feed.new_owner_at does not count.
ALTER TABLE subscription ADD COLUMN topic_at TEXT;

-- Why it was picked, as JSON. Null for picks from before, and for those of a day without chosen topics: their
-- reason is worked out when they are shown.
ALTER TABLE daily_pick ADD COLUMN reason TEXT;
-- The feed whose turn it was. Null when `reason` is.
ALTER TABLE daily_pick ADD COLUMN feed_id BLOB REFERENCES feed (id);

-- 0: the set of the day may still take new picks into its free places. Then a refresh ended at updated_at
-- before the set was started, or the user chose topics after it was closed. Only 1 counts as closed.
ALTER TABLE closed_day ADD COLUMN is_full INTEGER NOT NULL DEFAULT 1;

-- For the last pick of each feed. The rows of this table stay, so it only grows.
CREATE INDEX daily_pick_by_feed ON daily_pick (feed_id, first_day)
WHERE feed_id IS NOT NULL AND deleted_at IS NULL;
