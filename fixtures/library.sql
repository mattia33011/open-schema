-- A small SQLite database, written as a person would: what only SQLite has is all here.
CREATE TABLE author (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE ON CONFLICT IGNORE, -- as on the cover
  born int CHECK (born BETWEEN 0 AND 3000)
) STRICT;

CREATE TABLE IF NOT EXISTS "Book" (
  isbn varchar(13) PRIMARY KEY,
  title text DEFAULT 'it''s new' NOT NULL,
  author_id INTEGER REFERENCES AUTHOR ON DELETE SET NULL DEFERRABLE INITIALLY DEFERRED,
  "order" unsigned big int DEFAULT -1,
  price decimal(10,2) NOT NULL DEFAULT 0.0,
  added DEFAULT (datetime('now')),
  label TEXT AS (isbn || ' ' || title) STORED,
  short GENERATED ALWAYS AS (substr(title, 1, 10)) VIRTUAL
) WITHOUT ROWID;

/* A copy on a shelf. */
create table [copy] (
  isbn text not null references book(isbn),
  shelf text not null,
  n int,
  primary key (isbn, shelf),
  unique (shelf, n)
);

CREATE UNIQUE INDEX book_label ON Book (lower(label), "order") WHERE price > 0;
CREATE INDEX main.book_author ON book (author_id, title COLLATE NOCASE DESC);

CREATE VIEW cheap_book AS
  SELECT isbn,  title   -- two spaces
  FROM book WHERE price < 5;
CREATE VIEW IF NOT EXISTS main.shelf (name, copies) AS SELECT shelf, count(*) FROM copy GROUP BY shelf;

CREATE TRIGGER book_added AFTER INSERT ON book
WHEN new.added IS NULL
BEGIN
  UPDATE book SET added = datetime('now') WHERE isbn = new.isbn;
  INSERT INTO copy (isbn, shelf) SELECT b.isbn, 'new' FROM book b, author a WHERE a.id = b.author_id;
END;
CREATE TRIGGER cheap_book_new INSTEAD OF INSERT ON cheap_book BEGIN
  INSERT INTO book (isbn, title) VALUES (new.isbn, new.title);
END;

CREATE VIRTUAL TABLE book_search USING fts5(title, body, tokenize = "porter ascii");
