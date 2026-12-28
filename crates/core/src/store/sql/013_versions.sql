-- When this device first saw the text that is shown. Empty for texts from before, which count from
-- `article.first_seen`: see `versions::seen_at`. Writing it here would write the whole library again.
ALTER TABLE article_content ADD COLUMN seen_at TEXT;
-- The version whose text is shown, when the feed then sent a much shorter one. The text stands under what the
-- feed says now about title and authors, so it is a mixture, and never a version itself.
ALTER TABLE article_content ADD COLUMN text_of BLOB;
-- Whether `is_excerpt` is set only because a saved page stays before this text, which is whole.
ALTER TABLE article_content ADD COLUMN is_covered INTEGER NOT NULL DEFAULT 0;
-- When the user followed an address that somebody else may have by now: one of a feed that had stopped, and
-- that answered with nothing that was known, or that was added again. What was first seen before that is
-- from the old owner, also when the new one lists the same story at the same address.
ALTER TABLE feed ADD COLUMN new_owner_at TEXT;

-- The texts of an article that are not shown: earlier ones, and newer ones that did not take their place.
CREATE TABLE article_version (
    -- Tells when the row was written.
    id             BLOB PRIMARY KEY,
    article_id     BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    -- As in article_content.
    source         TEXT NOT NULL,
    -- SHA-256 of title, authors and blocks, so that the same text is kept once.
    hash           BLOB NOT NULL,
    seen_at        TEXT NOT NULL,
    -- The same until the text comes back, and then when it did. One that waits is newer than the shown text.
    last_seen_at   TEXT NOT NULL,
    -- The longest time that it stood without a break, in seconds, as far as that is known.
    stood          INTEGER NOT NULL DEFAULT 0,
    is_first       INTEGER NOT NULL DEFAULT 0,
    -- Whether it was once the text of its source that the reader could show. Otherwise it only waited: it was
    -- refused, much shorter, or behind a saved page. Nobody can tell later.
    was_shown      INTEGER NOT NULL DEFAULT 0,
    -- As in article_content, but always what the feed said.
    is_excerpt     INTEGER NOT NULL,
    lacks_pictures INTEGER NOT NULL,
    feed_version   INTEGER NOT NULL,
    block_format   INTEGER NOT NULL,
    -- Of the plain text, in bytes.
    text_length    INTEGER NOT NULL,
    -- Of `content`, before it was compressed.
    size           INTEGER NOT NULL,
    entry          TEXT,
    origin         TEXT,
    metadata       TEXT NOT NULL,
    -- {"blocks": [...], "tags": [...]} as JSON, compressed with zlib. Last, because SQLite reads all that
    -- stands before a column to get to it.
    content        BLOB NOT NULL,
    UNIQUE (article_id, source, hash)
) STRICT;

-- What the versions of the last day take, beside `bytes`: those that always stay, and those that go before a
-- new text is left out.
ALTER TABLE recent_content ADD COLUMN kept_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE recent_content ADD COLUMN loose_bytes INTEGER NOT NULL DEFAULT 0;
DROP INDEX recent_content_by_time;
CREATE INDEX recent_content_by_time
    ON recent_content (feed_id, saved_at, bytes, kept_bytes, loose_bytes);

-- Facts about the user. A mark belongs to a text and not to the article: that can join a story, which takes
-- "read" back, and its text can change after it was read.

-- Which texts of article_version the user read or saved. These are never dropped for newer ones.
CREATE TABLE article_version_state (
    id         BLOB PRIMARY KEY,
    version_id BLOB NOT NULL UNIQUE REFERENCES article_version (id) ON DELETE CASCADE,
    read_at    TEXT,
    saved_at   TEXT,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- The same for the texts of article_content. The marks go along when the text becomes a version. Not a
-- reference to that table, because each save replaces its row.
CREATE TABLE article_content_state (
    id           BLOB PRIMARY KEY,
    article_id   BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    source       TEXT NOT NULL,
    read_at      TEXT,
    saved_at     TEXT,
    -- When the user opened the article before its page was loaded: that page is then the one they read.
    next_read_at TEXT,
    updated_at   TEXT NOT NULL,
    device_id    BLOB NOT NULL,
    deleted_at   TEXT,
    UNIQUE (article_id, source)
) STRICT;
-- Nobody knows any more whether a text changed after it was read, so what is shown counts as that one. In a
-- damaged library two stories can show the same article, or one that is gone. It has to open all the same.
INSERT INTO article_content_state (id, article_id, source, read_at, saved_at, updated_at, device_id)
SELECT randomblob(16), shown.id, source, read_at, saved_at, updated_at, device_id
FROM item_state
JOIN article AS story ON story.id = item_state.article_id
JOIN article AS shown ON shown.id = ifnull(story.shown_id, story.id)
JOIN article_content ON article_content.article_id = shown.id
WHERE deleted_at IS NULL AND (read_at IS NOT NULL OR saved_at IS NOT NULL)
ON CONFLICT DO NOTHING;
