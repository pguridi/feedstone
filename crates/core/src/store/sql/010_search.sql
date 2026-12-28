-- The articles that can be searched, by the number that they have in the index.
CREATE TABLE search_row (
    id         INTEGER PRIMARY KEY,
    -- Without a cascade, so that code that deletes an article and forgets the index fails at once.
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id),
    -- Whether the index is out of date for it, as after its feed got another name. It is compared
    -- without the index until it is indexed again.
    outdated   INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX outdated_search_row ON search_row (id) WHERE outdated;
-- Holds no text, only which trigrams a row has. All of it can be made again: a later migration that
-- changes the indexed text marks all rows as outdated.
CREATE VIRTUAL TABLE search_index USING fts5 (
    text, content = '', contentless_delete = 1, detail = none, tokenize = 'trigram'
);
-- The articles from before are compared without the index until it has them. The newest get the
-- lowest numbers, because they are indexed first, and FTS5 is faster when the numbers go up.
INSERT INTO search_row (article_id, outdated)
SELECT id, 1 FROM article WHERE lead_id IS NULL ORDER BY sort_date DESC, id DESC;
