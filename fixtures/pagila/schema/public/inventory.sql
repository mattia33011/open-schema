CREATE TABLE public.inventory (
  inventory_id integer DEFAULT nextval('public.inventory_inventory_id_seq'::regclass) NOT NULL,
  film_id integer NOT NULL,
  store_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT inventory_pkey PRIMARY KEY (inventory_id)
);

ALTER TABLE public.inventory ADD CONSTRAINT inventory_film_id_fkey
  FOREIGN KEY (film_id) REFERENCES public.film (film_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.inventory ADD CONSTRAINT inventory_store_id_fkey
  FOREIGN KEY (store_id) REFERENCES public.store (store_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_store_id_film_id ON public.inventory (store_id, film_id);

ALTER TABLE public.inventory OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.inventory FOR EACH ROW EXECUTE FUNCTION public.last_updated();
