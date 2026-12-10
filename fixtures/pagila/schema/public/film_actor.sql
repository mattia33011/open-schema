CREATE TABLE public.film_actor (
  actor_id integer NOT NULL,
  film_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT film_actor_pkey PRIMARY KEY (actor_id, film_id)
);

ALTER TABLE public.film_actor ADD CONSTRAINT film_actor_actor_id_fkey
  FOREIGN KEY (actor_id) REFERENCES public.actor (actor_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.film_actor ADD CONSTRAINT film_actor_film_id_fkey
  FOREIGN KEY (film_id) REFERENCES public.film (film_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_fk_film_id ON public.film_actor (film_id);

ALTER TABLE public.film_actor OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.film_actor FOR EACH ROW EXECUTE FUNCTION public.last_updated();
