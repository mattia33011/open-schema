-- @comment What a recipe needs.
CREATE TABLE ingredient (
  id INTEGER,
  name TEXT COLLATE NOCASE NOT NULL,
  CONSTRAINT ingredient_pkey PRIMARY KEY (id),
  CONSTRAINT ingredient_name_key UNIQUE (name)
) STRICT;
