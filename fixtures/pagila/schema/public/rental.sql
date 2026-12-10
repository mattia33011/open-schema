CREATE TABLE public.rental (
  rental_id integer DEFAULT nextval('public.rental_rental_id_seq'::regclass) NOT NULL,
  rental_date timestamptz NOT NULL,
  inventory_id integer NOT NULL,
  customer_id integer NOT NULL,
  return_date timestamptz,
  staff_id integer NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  uuid uuid DEFAULT uuidv7() NOT NULL,
  CONSTRAINT rental_pkey PRIMARY KEY (rental_id)
);

ALTER TABLE public.rental ADD CONSTRAINT rental_customer_id_fkey
  FOREIGN KEY (customer_id) REFERENCES public.customer (customer_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.rental ADD CONSTRAINT rental_inventory_id_fkey
  FOREIGN KEY (inventory_id) REFERENCES public.inventory (inventory_id) ON DELETE RESTRICT ON UPDATE CASCADE;

ALTER TABLE public.rental ADD CONSTRAINT rental_staff_id_fkey
  FOREIGN KEY (staff_id) REFERENCES public.staff (staff_id) ON DELETE RESTRICT ON UPDATE CASCADE;

CREATE INDEX idx_fk_inventory_id ON public.rental (inventory_id);

CREATE UNIQUE INDEX idx_unq_rental_rental_date_inventory_id_customer_id ON public.rental (rental_date, inventory_id, customer_id);

CREATE UNIQUE INDEX rental_uuid_key ON public.rental (uuid);

ALTER TABLE public.rental OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.rental FOR EACH ROW EXECUTE FUNCTION public.last_updated();
