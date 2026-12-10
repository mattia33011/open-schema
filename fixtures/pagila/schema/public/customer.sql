CREATE TABLE public.customer (
  customer_id integer DEFAULT nextval('public.customer_customer_id_seq'::regclass) NOT NULL,
  store_id integer NOT NULL,
  first_name text NOT NULL,
  last_name text NOT NULL,
  email text,
  address_id integer NOT NULL,
  activebool boolean DEFAULT true NOT NULL,
  create_date date DEFAULT current_date NOT NULL,
  last_update timestamptz DEFAULT now(),
  active integer,
  uuid uuid DEFAULT uuidv7() NOT NULL,
  CONSTRAINT customer_pkey PRIMARY KEY (customer_id)
);

ALTER TABLE public.customer ADD CONSTRAINT customer_address_id_fkey
  FOREIGN KEY (address_id) REFERENCES public.address (address_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.customer ADD CONSTRAINT customer_store_id_fkey
  FOREIGN KEY (store_id) REFERENCES public.store (store_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_fk_address_id ON public.customer (address_id);

CREATE INDEX idx_fk_store_id ON public.customer (store_id);

CREATE INDEX idx_last_name ON public.customer (last_name);

CREATE UNIQUE INDEX customer_uuid_key ON public.customer (uuid);

ALTER TABLE public.customer OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.customer FOR EACH ROW EXECUTE FUNCTION public.last_updated();
