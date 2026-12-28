-- When this device first saw the text that is shown.
ALTER TABLE article_content ADD COLUMN seen_at TEXT;
-- The version whose text is shown, when the feed then sent a much shorter one. The text stands under what the
-- feed says now about title and authors, so it is a mixture, and never a version itself.
ALTER TABLE article_content ADD COLUMN text_of BLOB;
UPDATE article_content SET seen_at = (SELECT first_seen FROM article WHERE id = article_id);

-- The texts of an article that are not shown: earlier ones, and newer ones that did not take their place.
CREATE TABLE article_version (
    -- Tells when the row was written.
    id             BLOB PRIMARY KEY,
    article_id     BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    -- These are as in article_content.
    source         TEXT NOT NULL,
    feed_version   INTEGER NOT NULL,
    entry          TEXT,
    origin         TEXT,
    metadata       TEXT NOT NULL,
    block_format   INTEGER NOT NULL,
    is_excerpt     INTEGER NOT NULL,
    lacks_pictures INTEGER NOT NULL,
    -- {"blocks": [...], "tags": [...]} as JSON, compressed with zlib, and its size before that.
    content        BLOB NOT NULL,
    size           INTEGER NOT NULL,
    -- Of the plain text, in bytes.
    text_length    INTEGER NOT NULL,
    -- SHA-256 of title, authors and blocks, so that the same text is kept once.
    hash           BLOB NOT NULL,
    seen_at        TEXT NOT NULL,
    is_first       INTEGER NOT NULL DEFAULT 0,
    UNIQUE (article_id, source, hash)
) STRICT;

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
-- Nobody knows any more whether a text changed after it was read, so what is shown counts as that one.
INSERT INTO article_content_state (id, article_id, source, read_at, saved_at, updated_at, device_id)
SELECT randomblob(16), article_content.article_id, source, read_at, saved_at, updated_at, device_id
FROM item_state
JOIN article ON article.id = item_state.article_id
JOIN article_content ON article_content.article_id = ifnull(shown_id, article.id)
WHERE deleted_at IS NULL AND (read_at IS NOT NULL OR saved_at IS NOT NULL);
