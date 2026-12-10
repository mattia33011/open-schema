CREATE TABLE public.address (
  address_id integer DEFAULT nextval('public.address_address_id_seq'::regclass) NOT NULL,
  address text NOT NULL,
  address2 text,
  district text NOT NULL,
  city_id integer NOT NULL,
  postal_code text,
  phone text NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT address_pkey PRIMARY KEY (address_id)
);

ALTER TABLE public.address ADD CONSTRAINT address_city_id_fkey
  FOREIGN KEY (city_id) REFERENCES public.city (city_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_fk_city_id ON public.address (city_id);

ALTER TABLE public.address OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.address FOR EACH ROW EXECUTE FUNCTION public.last_updated();
