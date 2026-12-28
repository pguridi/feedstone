-- Where the article leads, as compared between feeds. Null until it was worked out, '' for none.
-- With '!' before it, an edit of the entry led there, and the article joined no story since. When it
-- does, it brings neither "read" nor "done", or a hostile feed could close the stories of others.
-- '?' before all of that is the place from before a change, until the new one is worked out.
ALTER TABLE article ADD COLUMN page_key TEXT;
-- The article that stands for this one in lists. Null for one that stands for itself.
ALTER TABLE article ADD COLUMN lead_id BLOB REFERENCES article (id);
-- Of a lead: the member whose content is shown. Null for its own.
ALTER TABLE article ADD COLUMN shown_id BLOB REFERENCES article (id);
-- Where the content came from. Of a feed, the site that answered, without the path, which may be
-- private. Only on a host that many people share, the first part of the path names the site too. Of a
-- page, its final address. Null for what was saved before.
ALTER TABLE article_content ADD COLUMN origin TEXT;
CREATE INDEX article_by_page ON article (page_key);
-- Without the leads. Otherwise SQLite would use it for them, and sort all of them for each list.
CREATE INDEX article_by_lead ON article (lead_id) WHERE lead_id IS NOT NULL;
-- For the lists, which show only leads.
CREATE INDEX lead_by_date ON article (sort_date DESC, id DESC) WHERE lead_id IS NULL;

DROP VIEW article_card;
-- An article as shown in a list, once for each group. A migration that rebuilds one of its tables
-- must drop it first.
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
    ) AS important
FROM article
LEFT JOIN item_state ON item_state.article_id = article.id AND item_state.deleted_at IS NULL
WHERE article.lead_id IS NULL;
