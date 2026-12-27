-- The link, title and date of the entry that `feed_version` stands for, as JSON. They tell whether
-- an outdated page is still that of the same story. Null for a page that was already outdated.
ALTER TABLE article_content ADD COLUMN entry TEXT;
UPDATE article_content SET entry = (
    SELECT json_object('link', normalized_link, 'title_key', title_key, 'published', published)
    FROM item
    WHERE item.article_id = article_content.article_id AND fingerprint = feed_version
    ORDER BY id DESC
    LIMIT 1
);
