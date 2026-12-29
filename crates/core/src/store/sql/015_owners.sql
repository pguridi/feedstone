-- Local only: never synced. Each time at which the address of a feed may have got another owner. The last one is also
-- in feed.new_owner_at.
CREATE TABLE feed_owner (
    feed_id         BLOB NOT NULL REFERENCES feed (id) ON DELETE CASCADE,
    since           TEXT NOT NULL,
    -- 1 for one from before this table, when only the last one was kept: nobody knows who wrote what before it.
    may_hide_others INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (feed_id, since)
) STRICT, WITHOUT ROWID;

INSERT INTO feed_owner (feed_id, since, may_hide_others)
SELECT id, new_owner_at, 1 FROM feed WHERE new_owner_at IS NOT NULL;
