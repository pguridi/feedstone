-- Whether the feed left out pictures of the article. Never for a page.
ALTER TABLE article_content ADD COLUMN lacks_pictures INTEGER NOT NULL DEFAULT 0;
