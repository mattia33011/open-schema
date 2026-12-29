-- @flag yellow to review
CREATE TABLE book (
  isbn VARCHAR(13) NOT NULL,
  title TEXT DEFAULT 'it''s new' NOT NULL,
  author_id INTEGER,
  "order" UNSIGNED BIG INT DEFAULT -1,
  price DECIMAL(10,2) DEFAULT 0.0 NOT NULL ON CONFLICT REPLACE,
  added TEXT DEFAULT (datetime('now')),
  extra,
  -- @note never written
  label TEXT GENERATED ALWAYS AS (isbn || ' ' || title) STORED,
  short TEXT GENERATED ALWAYS AS (substr(title, 1, 10)) VIRTUAL,
  CONSTRAINT book_pkey PRIMARY KEY (isbn),
  CONSTRAINT "positive price" CHECK (price >= 0),
  -- @note the author may go
  CONSTRAINT book_author_id_fkey FOREIGN KEY (author_id) REFERENCES author (id) ON DELETE SET NULL ON UPDATE CASCADE DEFERRABLE INITIALLY DEFERRED
) WITHOUT ROWID;

CREATE INDEX book_author ON book (author_id, title COLLATE NOCASE DESC);

-- @note only the ones on sale
CREATE UNIQUE INDEX book_label ON book (lower(label), "order") WHERE price > 0;

CREATE TRIGGER book_added AFTER INSERT ON book
WHEN new.added IS NULL
BEGIN
  -- the text stays as it was
  UPDATE book SET added = datetime('now') WHERE isbn = new.isbn;
  SELECT 1;
END;
