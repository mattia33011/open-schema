CREATE TABLE public.film_category (
  film_id integer NOT NULL,
  category_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT film_category_pkey PRIMARY KEY (film_id, category_id)
);

ALTER TABLE public.film_category ADD CONSTRAINT film_category_category_id_fkey
  FOREIGN KEY (category_id) REFERENCES public.category (category_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.film_category ADD CONSTRAINT film_category_film_id_fkey
  FOREIGN KEY (film_id) REFERENCES public.film (film_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.film_category OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.film_category FOR EACH ROW EXECUTE FUNCTION public.last_updated();
