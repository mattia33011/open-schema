-- @group sales
-- The customers of the shop: città, naïve.
CREATE TABLE customers (
  id INTEGER PRIMARY KEY AUTOINCREMENT, -- @color blue
  big UNSIGNED BIG INT,
  name VARYING CHARACTER(255) NOT NULL,
  ratio DOUBLE PRECISION,
  untyped
);

CREATE TABLE codes (code TEXT PRIMARY KEY, n INT, x ANY) STRICT;

CREATE TABLE order_lines (
  order_id INTEGER NOT NULL,
  line INTEGER NOT NULL,
  note TEXT /* free text */,
  PRIMARY KEY (order_id, line) ON CONFLICT REPLACE,
  UNIQUE (note) ON CONFLICT IGNORE,
  CHECK (line > 0) ON CONFLICT ABORT
) WITHOUT ROWID;

CREATE TABLE both_options (a TEXT PRIMARY KEY) WITHOUT ROWID, STRICT;

CREATE TRIGGER IF NOT EXISTS customers_renamed
AFTER UPDATE OF name ON customers
FOR EACH ROW WHEN old.name <> new.name
BEGIN
  -- keep the history; this semicolon is in a comment
  INSERT INTO order_lines (order_id, line, note) VALUES (new.id, 1, 'was; ' || old.name);
  DELETE FROM order_lines WHERE order_id = 0;
END;

CREATE VIEW names AS SELECT name FROM customers;
CREATE TRIGGER names_insert INSTEAD OF INSERT ON names BEGIN
  INSERT INTO customers (name) VALUES (new.name);
END;

CREATE INDEX lines_note ON order_lines (lower(note)) WHERE note IS NOT NULL;
-- the end of the file
