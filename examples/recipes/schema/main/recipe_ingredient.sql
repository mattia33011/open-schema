-- @comment How much of each ingredient a recipe takes.
CREATE TABLE recipe_ingredient (
  recipe_id INTEGER NOT NULL,
  ingredient_id INTEGER NOT NULL,
  quantity REAL,
  unit TEXT,
  CONSTRAINT recipe_ingredient_pkey PRIMARY KEY (recipe_id, ingredient_id),
  CONSTRAINT recipe_ingredient_recipe_id_fkey FOREIGN KEY (recipe_id) REFERENCES recipe (id) ON DELETE CASCADE,
  CONSTRAINT recipe_ingredient_ingredient_id_fkey FOREIGN KEY (ingredient_id) REFERENCES ingredient (id)
) STRICT, WITHOUT ROWID;

CREATE INDEX recipe_ingredient_ingredient_idx ON recipe_ingredient (ingredient_id);
