-- @comment Who writes the books.
-- @comment
-- @comment One row for each name on a cover.
CREATE TABLE author (
  id INTEGER,
  -- @comment As on the cover.
  name TEXT COLLATE NOCASE NOT NULL,
  born INT,
  CONSTRAINT author_pkey PRIMARY KEY (id AUTOINCREMENT),
  CONSTRAINT author_name_key UNIQUE (name) ON CONFLICT IGNORE,
  CONSTRAINT author_born_check CHECK (born IS NULL OR born BETWEEN 0 AND 3000)
) STRICT;
