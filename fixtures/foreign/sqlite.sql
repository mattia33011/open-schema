-- Synthetic SQLite schema (.schema output).
CREATE TABLE author (id INTEGER PRIMARY KEY, name TEXT NOT NULL, born INTEGER);
CREATE TABLE book (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  author_id INTEGER NOT NULL REFERENCES author(id) ON DELETE CASCADE,
  title TEXT NOT NULL COLLATE NOCASE,
  price REAL DEFAULT 0,
  data BLOB,
  tags,
  UNIQUE (author_id, title)
);
CREATE INDEX book_title ON book (title);
CREATE TABLE note (body TEXT) WITHOUT ROWID;
PRAGMA foreign_keys = ON;
CREATE TRIGGER book_touch AFTER UPDATE ON book BEGIN
  UPDATE book SET price = price WHERE id = NEW.id;
END;
CREATE TABLE last (x INTEGER);
