-- Local only: never synced. What is read and saved, here and on the sync server.

-- The name that the feed has there, as plain text. The user can change it there, so it tells one feed better than ours.
ALTER TABLE server_feed ADD COLUMN there_title TEXT;
-- Whether the lists of all and of unread articles there leave out those of this feed. "Read" is not taken for it then.
ALTER TABLE server_feed ADD COLUMN is_aside INTEGER NOT NULL DEFAULT 0;
-- The address before the server changed it, until an article showed that it is the same feed.
ALTER TABLE server_feed ADD COLUMN renamed_from TEXT;
-- How our articles were when they were last compared with those there. Null when something changed there since then.
ALTER TABLE server_feed ADD COLUMN compared TEXT;

-- When the user said that nothing was restored. What was known before does not count as a sign of it any more.
ALTER TABLE server ADD COLUMN trusted_at TEXT;
-- When the user last answered about stars. Those from before do not count for the limits of 7 days.
ALTER TABLE server ADD COLUMN stars_answered_at TEXT;
-- How many changes never reached the server and are not tried any more.
ALTER TABLE server ADD COLUMN changes_given_up INTEGER NOT NULL DEFAULT 0;
-- How many starred articles there were not found here, and how many were not looked at yet, by the last sync.
ALTER TABLE server ADD COLUMN stars_not_found INTEGER NOT NULL DEFAULT 0;
ALTER TABLE server ADD COLUMN stars_not_seen INTEGER NOT NULL DEFAULT 0;

-- The articles there. No match with ours is stored: it is found anew from the links, titles and dates of a feed.
CREATE TABLE server_item (
    there_id    INTEGER PRIMARY KEY,
    -- The ID of its feed there, such as 'feed/5'.
    there_feed  TEXT NOT NULL,
    -- Hashes, and the date in seconds: see `Print` in `sync/protocol.rs`.
    link        INTEGER,
    title       INTEGER,
    published   INTEGER,
    seen_at     TEXT NOT NULL,
    asked_at    TEXT NOT NULL,
    -- Since when the server does not have it any more.
    gone_at     TEXT,
    -- What the server said last, and for which article of ours. Only a difference from that is a change. Null
    -- when it was not told.
    article_id  BLOB REFERENCES article (id) ON DELETE SET NULL,
    is_read     INTEGER,
    is_saved    INTEGER,
    -- Whether it was none of ours when it was last asked for.
    is_unpaired INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX server_item_by_feed ON server_item (there_feed);
CREATE INDEX server_item_by_article ON server_item (article_id) WHERE article_id IS NOT NULL;

-- What the user did here and the server has not confirmed. One for each article and mark: a newer one takes its place.
CREATE TABLE server_change (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    -- 'read' or 'saved'.
    mark       TEXT NOT NULL,
    wanted     INTEGER NOT NULL,
    -- What was sent last and may have arrived. Null when nothing was.
    sent       INTEGER,
    -- Whether it was the opposite before the click. Then the opposite click takes a change out that was not sent.
    by_click   INTEGER NOT NULL,
    changed_at TEXT NOT NULL,
    -- How often the server did not do it, and until when it is not tried again.
    failures   INTEGER NOT NULL DEFAULT 0,
    next_at    TEXT,
    PRIMARY KEY (article_id, mark)
) STRICT, WITHOUT ROWID;

-- The stars that the server took away or brought, for the limits of 7 days, for Undo, and for those that wait.
CREATE TABLE server_star (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    -- 1 for one that came, 0 for one that went.
    is_new     INTEGER NOT NULL,
    at         TEXT NOT NULL,
    -- Whether nothing was done yet, because too many came or went.
    waits      INTEGER NOT NULL,
    -- Of one that went: since when it was saved.
    saved_at   TEXT,
    PRIMARY KEY (article_id, is_new)
) STRICT, WITHOUT ROWID;
