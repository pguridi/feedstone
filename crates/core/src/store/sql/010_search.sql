-- The articles that can be searched, by the number that they have in the index.
CREATE TABLE search_row (
    id         INTEGER PRIMARY KEY,
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id) ON DELETE CASCADE
) STRICT;
-- Holds no text, only which trigrams a row has.
CREATE VIRTUAL TABLE search_index USING fts5 (
    text, content = '', contentless_delete = 1, detail = none, tokenize = 'trigram'
);
