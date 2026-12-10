CREATE TABLE public.category (
  category_id integer DEFAULT nextval('public.category_category_id_seq'::regclass) NOT NULL,
  name text NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT category_pkey PRIMARY KEY (category_id)
);

ALTER TABLE public.category OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.category FOR EACH ROW EXECUTE FUNCTION public.last_updated();
