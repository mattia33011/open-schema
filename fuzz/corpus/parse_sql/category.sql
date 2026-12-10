CREATE TABLE store.category (
  id integer,
  parent_id integer,
  name text NOT NULL,
  CONSTRAINT category_pkey PRIMARY KEY (id)
);

ALTER TABLE store.category ADD CONSTRAINT category_parent_id_fkey
  FOREIGN KEY (parent_id) REFERENCES store.category (id);
