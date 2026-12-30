-- @comment What can be cooked.
CREATE TABLE recipe (
  id INTEGER,
  title TEXT COLLATE NOCASE NOT NULL,
  -- @comment From start to table.
  minutes INTEGER,
  notes TEXT,
  CONSTRAINT recipe_pkey PRIMARY KEY (id),
  CONSTRAINT recipe_minutes_check CHECK (minutes > 0)
) STRICT;
