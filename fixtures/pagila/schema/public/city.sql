CREATE TABLE public.city (
  city_id integer DEFAULT nextval('public.city_city_id_seq'::regclass) NOT NULL,
  city text NOT NULL,
  country_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT city_pkey PRIMARY KEY (city_id)
);

ALTER TABLE public.city ADD CONSTRAINT city_country_id_fkey
  FOREIGN KEY (country_id) REFERENCES public.country (country_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_fk_country_id ON public.city (country_id);

ALTER TABLE public.city OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.city FOR EACH ROW EXECUTE FUNCTION public.last_updated();
