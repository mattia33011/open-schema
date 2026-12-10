CREATE TABLE public.staff (
  staff_id integer DEFAULT nextval('public.staff_staff_id_seq'::regclass) NOT NULL,
  first_name text NOT NULL,
  last_name text NOT NULL,
  address_id integer NOT NULL,
  email text,
  store_id integer NOT NULL,
  active boolean DEFAULT true NOT NULL,
  username text NOT NULL,
  password text,
  last_update timestamptz DEFAULT now() NOT NULL,
  picture bytea,
  CONSTRAINT staff_pkey PRIMARY KEY (staff_id)
);

ALTER TABLE public.staff ADD CONSTRAINT staff_address_id_fkey
  FOREIGN KEY (address_id) REFERENCES public.address (address_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.staff ADD CONSTRAINT staff_store_id_fkey
  FOREIGN KEY (store_id) REFERENCES public.store (store_id);

ALTER TABLE public.staff OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.staff FOR EACH ROW EXECUTE FUNCTION public.last_updated();
