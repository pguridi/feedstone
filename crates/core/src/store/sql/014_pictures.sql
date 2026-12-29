-- Local only: never synced. A file is the SHA-256 of a small copy, which has it as its name.

-- One row for each feed that named a picture or was asked for its icon since this migration. Without a row, a followed
-- feed is due.
CREATE TABLE feed_icon (
    feed_id  BLOB PRIMARY KEY REFERENCES feed (id) ON DELETE CASCADE,
    -- The picture that the feed names. It may hold a token.
    offered  TEXT,
    -- Null for a letter.
    file     BLOB,
    -- Null for now.
    next_at  TEXT,
    -- In a row.
    failures INTEGER NOT NULL DEFAULT 0
) STRICT;

-- Another site has another icon, whoever writes it. A migration that builds `feed` anew must write this again.
CREATE TRIGGER icon_of_another_site AFTER UPDATE OF site ON feed WHEN old.site IS NOT new.site
BEGIN
    UPDATE feed_icon SET file = NULL, next_at = NULL, failures = 0 WHERE feed_id = new.id;
END;

-- A row says that the article was looked at, also when nothing was found.
CREATE TABLE thumbnail (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    -- 'feed' or 'page', as in article_content.
    source     TEXT NOT NULL,
    -- The `feed_version` that it was made for. With another one, look again.
    version    INTEGER NOT NULL,
    -- SHA-256 of the addresses that were to be asked, so that an edit which leaves them asks nobody.
    asked      BLOB NOT NULL,
    -- SHA-256 of the address that the picture came from, to find logos.
    address    BLOB,
    -- Null for no picture.
    file       BLOB,
    -- Network errors.
    failures   INTEGER NOT NULL DEFAULT 0,
    made_at    TEXT NOT NULL,
    PRIMARY KEY (article_id, source)
) STRICT, WITHOUT ROWID;
CREATE INDEX thumbnail_by_date ON thumbnail (made_at);

-- For the limits of a day. Not in `thumbnail`, whose rows are replaced when an entry changes. A row goes after
-- 24 hours. Only hosts, because an address may hold a token.
CREATE TABLE picture_request (
    -- Never given twice, because a row can go while its request still runs.
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    asked_at TEXT NOT NULL,
    -- No reference: leaving a feed must not reset its limit.
    feed_id  BLOB NOT NULL,
    -- Both are null for an icon, which does not count for a host.
    named    TEXT,
    -- Null when it is the same one, or nobody answered.
    answered TEXT,
    -- In bytes. The most that it may load, until it is over.
    loaded   INTEGER NOT NULL
) STRICT;
CREATE INDEX picture_request_by_date ON picture_request (asked_at);

-- Until when no page of the feed is asked for a picture, because the last ones were of no use.
ALTER TABLE fetch_state ADD COLUMN no_page_pictures_until TEXT;

-- Whose pictures may stand beside title and site: 'own' (those of the feed, then of the page), 'page' or
-- 'feed'. Empty for nobody's. Null until it was worked out, and then there are none either: doing that here
-- would take minutes in a large library.
ALTER TABLE article ADD COLUMN pictures_of TEXT;
CREATE INDEX article_without_pictures_of ON article (id) WHERE pictures_of IS NULL;

-- The icon of the feed that an article came from, once for each item: the newest one counts. None for what was
-- there before the address of the feed may have got another owner, whose icon it is now.
CREATE VIEW entry_icon AS
SELECT item.article_id, item.id AS item_id,
    CASE WHEN new_owner_at IS NULL OR new_owner_at <= (
        -- Read only then, because it stands behind the whole text.
        SELECT ifnull(seen_at, first_seen)
        FROM article_content JOIN article ON article.id = article_content.article_id
        WHERE article_content.article_id = item.article_id AND source = 'feed'
    ) THEN file END AS file
FROM item
JOIN feed ON feed.id = item.feed_id
JOIN feed_icon ON feed_icon.feed_id = item.feed_id;

DROP VIEW article_card;
-- As in 009, with `icon` and `thumbnail`. A migration that rebuilds one of its tables must drop it first.
CREATE VIEW article_card AS
SELECT
    article.id,
    title,
    coalesce(
        site_name,
        -- The newest item is the one its feed uses now.
        (SELECT feed.title FROM item JOIN feed ON feed.id = feed_id
         WHERE item.article_id = ifnull(article.shown_id, article.id)
         ORDER BY item.id DESC
         LIMIT 1)
    ) AS site,
    (SELECT name FROM article_author
     WHERE article_author.article_id = article.id
     ORDER BY position
     LIMIT 1) AS author,
    sort_date,
    first_seen,
    read_at IS NOT NULL OR ifnull(is_old, 0) AS read,
    done_at IS NOT NULL AS done,
    saved_at IS NOT NULL AS saved,
    -- Asked before the feeds, so that Home is quick when everything is done.
    NOT EXISTS (
        SELECT 1 FROM item_state AS closed
        WHERE closed.article_id = article.id AND closed.deleted_at IS NULL
            AND (closed.done_at IS NOT NULL OR closed.is_old)
    ) AND EXISTS (
        SELECT 1 FROM article AS member
        JOIN item ON item.article_id = member.id
        JOIN subscription USING (feed_id)
        WHERE (member.id = article.id OR member.lead_id = article.id)
            AND subscription.deleted_at IS NULL
    ) AS on_home,
    NOT ifnull(is_old, 0) AND EXISTS (
        SELECT 1 FROM article AS member
        JOIN item ON item.article_id = member.id
        JOIN subscription USING (feed_id)
        WHERE (member.id = article.id OR member.lead_id = article.id)
            AND subscription.deleted_at IS NULL AND important
    ) AS important,
    -- Whose picture may stand beside this title and site is written with them, so they always agree.
    CASE WHEN pictures_of IN ('own', 'feed') THEN (
        SELECT file FROM entry_icon
        WHERE entry_icon.article_id = ifnull(article.shown_id, article.id)
        ORDER BY item_id DESC
        LIMIT 1
    ) END AS icon,
    -- 'feed' comes before 'page'.
    (SELECT file FROM thumbnail
     WHERE thumbnail.article_id = ifnull(article.shown_id, article.id) AND file IS NOT NULL
         AND (pictures_of = 'own' OR source = pictures_of)
     ORDER BY source
     LIMIT 1) AS thumbnail
FROM article
LEFT JOIN item_state ON item_state.article_id = article.id AND item_state.deleted_at IS NULL
WHERE article.lead_id IS NULL;

-- So that each feed names its picture once more.
UPDATE fetch_state SET etag = NULL, last_modified = NULL;
