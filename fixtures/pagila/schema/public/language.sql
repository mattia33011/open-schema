CREATE TABLE public.language (
  language_id integer DEFAULT nextval('public.language_language_id_seq'::regclass) NOT NULL,
  name text NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT language_pkey PRIMARY KEY (language_id)
);

ALTER TABLE public.language OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.language FOR EACH ROW EXECUTE FUNCTION public.last_updated();
