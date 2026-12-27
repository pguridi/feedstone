-- IDs are UUIDv7 in 16 bytes. Times are UTC text of one fixed length, so they sort as text.

-- Facts about articles. They may be shared one day, so nothing here is about the user.

CREATE TABLE feed (
    id    BLOB PRIMARY KEY,
    -- May hold a private token: never log it.
    url   TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL
) STRICT;

-- Each `*_origin` says where the value came from. It is null when there is no value.
CREATE TABLE article (
    id                 BLOB PRIMARY KEY,
    first_seen         TEXT NOT NULL,
    sort_date          TEXT NOT NULL,
    title              TEXT,
    title_origin       TEXT,
    -- The authors are in `article_author`.
    authors_origin     TEXT,
    published          TEXT,
    published_exact    INTEGER,
    published_origin   TEXT,
    updated            TEXT,
    updated_exact      INTEGER,
    updated_origin     TEXT,
    description        TEXT,
    description_origin TEXT,
    image              TEXT,
    image_origin       TEXT,
    language           TEXT,
    language_origin    TEXT,
    site_name          TEXT,
    site_name_origin   TEXT,
    section            TEXT,
    section_origin     TEXT,
    kind               TEXT,
    kind_origin        TEXT,
    canonical          TEXT,
    canonical_origin   TEXT,
    word_count         INTEGER NOT NULL
) STRICT;
CREATE INDEX article_by_date ON article (sort_date DESC, id DESC);

CREATE TABLE article_content (
    article_id    BLOB PRIMARY KEY REFERENCES article (id) ON DELETE CASCADE,
    -- Where the content, metadata and tags came from: 'feed' or 'page'.
    source        TEXT NOT NULL,
    -- The feed's entry changed after the page was saved.
    page_outdated INTEGER NOT NULL DEFAULT 0,
    block_format  INTEGER NOT NULL,
    -- JSON.
    blocks        TEXT NOT NULL,
    text          TEXT NOT NULL
) STRICT;

CREATE TABLE article_author (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    name       TEXT NOT NULL,
    PRIMARY KEY (article_id, position)
) STRICT, WITHOUT ROWID;

-- Every publisher tag, also those that are site-wide.
CREATE TABLE article_tag (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    display    TEXT NOT NULL,
    key        TEXT NOT NULL,
    PRIMARY KEY (article_id, position)
) STRICT, WITHOUT ROWID;

-- One entry in one feed. Several items may lead to the same article.
CREATE TABLE item (
    -- Grows with each new item, so the highest of an article is the one its feed uses now.
    id              INTEGER PRIMARY KEY,
    feed_id         BLOB NOT NULL REFERENCES feed (id) ON DELETE CASCADE,
    item_key        TEXT NOT NULL,
    article_id      BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    link            TEXT,
    normalized_link TEXT,
    -- The title without case and repeated spaces. Null when there is none.
    title_key       TEXT,
    -- Of the feed's last entry, link included, because the article may hold its page instead.
    fingerprint     INTEGER NOT NULL,
    UNIQUE (feed_id, item_key)
) STRICT;
CREATE INDEX item_by_link ON item (feed_id, normalized_link, title_key);
CREATE INDEX item_by_article ON item (article_id);

-- Facts about the user. `deleted_at` marks a deletion, so that it can be synced.

CREATE TABLE subscription (
    id         BLOB PRIMARY KEY,
    feed_id    BLOB NOT NULL UNIQUE REFERENCES feed (id),
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

CREATE TABLE item_state (
    id         BLOB PRIMARY KEY,
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id),
    read_at    TEXT,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;

-- Local only: never synced.

-- This device's ID, in a single row.
CREATE TABLE device (
    only_row INTEGER PRIMARY KEY CHECK (only_row = 1),
    id       BLOB NOT NULL
) STRICT;

CREATE TABLE fetch_state (
    feed_id       BLOB PRIMARY KEY REFERENCES feed (id) ON DELETE CASCADE,
    etag          TEXT,
    last_modified TEXT,
    next_at       TEXT,
    failures      INTEGER NOT NULL
) STRICT;
