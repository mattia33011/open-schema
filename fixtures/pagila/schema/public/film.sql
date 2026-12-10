CREATE TABLE public.film (
  film_id integer DEFAULT nextval('public.film_film_id_seq'::regclass) NOT NULL,
  title text NOT NULL,
  description text,
  release_year public.year,
  language_id integer NOT NULL,
  original_language_id integer,
  rental_duration smallint DEFAULT 3 NOT NULL,
  rental_rate numeric(4,2) DEFAULT 4.99 NOT NULL,
  length smallint,
  replacement_cost numeric(5,2) DEFAULT 19.99 NOT NULL,
  rating public.mpaa_rating DEFAULT 'G'::public.mpaa_rating,
  last_update timestamptz DEFAULT now() NOT NULL,
  special_features text[],
  fulltext tsvector NOT NULL,
  length_hours numeric(4,2) GENERATED ALWAYS AS (round(length / 60.0, 2)) VIRTUAL,
  CONSTRAINT film_pkey PRIMARY KEY (film_id)
);

ALTER TABLE public.film ADD CONSTRAINT film_language_id_fkey
  FOREIGN KEY (language_id) REFERENCES public.language (language_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.film ADD CONSTRAINT film_original_language_id_fkey
  FOREIGN KEY (original_language_id) REFERENCES public.language (language_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX film_fulltext_idx ON public.film USING gist (fulltext);

CREATE INDEX idx_fk_language_id ON public.film (language_id);

CREATE INDEX idx_fk_original_language_id ON public.film (original_language_id);

CREATE INDEX idx_title ON public.film (title);

ALTER TABLE public.film OWNER TO postgres;

CREATE TRIGGER film_fulltext_trigger BEFORE INSERT OR UPDATE ON public.film FOR EACH ROW EXECUTE FUNCTION tsvector_update_trigger('fulltext', 'pg_catalog.english', 'title', 'description');

CREATE TRIGGER last_updated BEFORE UPDATE ON public.film FOR EACH ROW EXECUTE FUNCTION public.last_updated();
