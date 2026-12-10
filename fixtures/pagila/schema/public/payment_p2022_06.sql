CREATE TABLE public.payment_p2022_06 (
  payment_id integer DEFAULT nextval('public.payment_payment_id_seq'::regclass) NOT NULL,
  customer_id integer NOT NULL,
  staff_id integer NOT NULL,
  rental_id integer NOT NULL,
  amount numeric(5,2) NOT NULL,
  payment_date timestamptz NOT NULL,
  uuid uuid DEFAULT uuidv7() NOT NULL
);

ALTER TABLE public.payment_p2022_06 ADD CONSTRAINT payment_p2022_06_customer_id_fkey
  FOREIGN KEY (customer_id) REFERENCES public.customer (customer_id);

ALTER TABLE public.payment_p2022_06 ADD CONSTRAINT payment_p2022_06_rental_id_fkey
  FOREIGN KEY (rental_id) REFERENCES public.rental (rental_id);

ALTER TABLE public.payment_p2022_06 ADD CONSTRAINT payment_p2022_06_staff_id_fkey
  FOREIGN KEY (staff_id) REFERENCES public.staff (staff_id);

CREATE INDEX idx_fk_payment_p2022_06_customer_id ON public.payment_p2022_06 (customer_id);

CREATE INDEX idx_fk_payment_p2022_06_staff_id ON public.payment_p2022_06 (staff_id);

CREATE INDEX payment_p2022_06_customer_id_idx ON public.payment_p2022_06 (customer_id);

ALTER TABLE public.payment_p2022_06 OWNER TO postgres;
