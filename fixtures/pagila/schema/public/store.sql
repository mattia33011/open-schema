CREATE TABLE public.store (
  store_id integer DEFAULT nextval('public.store_store_id_seq'::regclass) NOT NULL,
  manager_staff_id integer NOT NULL,
  address_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT store_pkey PRIMARY KEY (store_id)
);

ALTER TABLE public.store ADD CONSTRAINT store_address_id_fkey
  FOREIGN KEY (address_id) REFERENCES public.address (address_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE UNIQUE INDEX idx_unq_manager_staff_id ON public.store (manager_staff_id);

ALTER TABLE public.store OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.store FOR EACH ROW EXECUTE FUNCTION public.last_updated();
