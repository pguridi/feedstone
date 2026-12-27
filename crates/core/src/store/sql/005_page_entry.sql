-- The link, title and date of the entry that `feed_version` stands for, as JSON. They tell whether
-- an outdated page is still that of the same story. Null in rows from before.
ALTER TABLE article_content ADD COLUMN entry TEXT;
