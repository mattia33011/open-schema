CREATE TABLE public.country (
  country_id integer DEFAULT nextval('public.country_country_id_seq'::regclass) NOT NULL,
  country text NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT country_pkey PRIMARY KEY (country_id)
);

ALTER TABLE public.country OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.country FOR EACH ROW EXECUTE FUNCTION public.last_updated();
