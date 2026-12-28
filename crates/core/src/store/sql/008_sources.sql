ALTER TABLE feed ADD COLUMN no_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item ADD COLUMN discussion TEXT;
ALTER TABLE item ADD COLUMN points INTEGER;

-- When the user added the feed, also when it was removed before. Null for feeds from before this.
ALTER TABLE subscription ADD COLUMN added_at TEXT;
-- Null until the user decides: then the address tells.
ALTER TABLE subscription ADD COLUMN private INTEGER;
ALTER TABLE subscription ADD COLUMN full_page INTEGER NOT NULL DEFAULT 0;
-- What the user or an imported file calls the feed. Null for the feed's own title.
ALTER TABLE subscription ADD COLUMN name TEXT;
-- How often to check the feed. Null for the choice of the app, which is in `setting`.
ALTER TABLE subscription ADD COLUMN check_interval TEXT;
-- Whether the article was already old when the user added its feed. It is no news then.
ALTER TABLE item_state ADD COLUMN is_old INTEGER NOT NULL DEFAULT 0;

-- Folders may stand in each other. No parent is the top level.
CREATE TABLE folder (
    id         BLOB PRIMARY KEY,
    parent_id  BLOB REFERENCES folder (id),
    name       TEXT NOT NULL,
    -- Digits of a fraction, from 0-9A-Za-z. Shared by the folders and feeds beside each other.
    position   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;
CREATE INDEX folder_by_parent ON folder (parent_id);

-- Where a feed stands: once in each folder at most. No folder is the top level.
CREATE TABLE folder_feed (
    id         BLOB PRIMARY KEY,
    folder_id  BLOB REFERENCES folder (id),
    feed_id    BLOB NOT NULL REFERENCES feed (id),
    position   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;
-- Deleted places do not count, or a feed could not move back to where it was.
CREATE UNIQUE INDEX folder_feed_once ON folder_feed (ifnull(folder_id, x''), feed_id)
    WHERE deleted_at IS NULL;
CREATE INDEX folder_feed_by_feed ON folder_feed (feed_id);

-- The feeds that are there stand at the top level, by name. Letters outside ASCII come last. The
-- IDs are those of the subscriptions, which are UUIDv7 and unused in this table.
INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
SELECT
    subscription.id, NULL, feed_id,
    printf('%08dV', row_number() OVER (ORDER BY title COLLATE NOCASE, feed.id)),
    updated_at, device_id
FROM subscription JOIN feed ON feed.id = feed_id;

-- Local only: never synced.

-- The host and port on a private network that the user confirmed for a feed, on this device.
CREATE TABLE allowed_host (
    feed_id BLOB PRIMARY KEY REFERENCES feed (id) ON DELETE CASCADE,
    host    TEXT NOT NULL,
    port    INTEGER NOT NULL
) STRICT;
-- The automatic interval, measured from the dates of the last posts.
ALTER TABLE fetch_state ADD COLUMN interval_s INTEGER;
