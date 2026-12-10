CREATE TABLE public.payment_p2022_01 (
  payment_id integer DEFAULT nextval('public.payment_payment_id_seq'::regclass) NOT NULL,
  customer_id integer NOT NULL,
  staff_id integer NOT NULL,
  rental_id integer NOT NULL,
  amount numeric(5,2) NOT NULL,
  payment_date timestamptz NOT NULL,
  uuid uuid DEFAULT uuidv7() NOT NULL
);

ALTER TABLE public.payment_p2022_01 ADD CONSTRAINT payment_p2022_01_customer_id_fkey
  FOREIGN KEY (customer_id) REFERENCES public.customer (customer_id);

ALTER TABLE public.payment_p2022_01 ADD CONSTRAINT payment_p2022_01_rental_id_fkey
  FOREIGN KEY (rental_id) REFERENCES public.rental (rental_id);

ALTER TABLE public.payment_p2022_01 ADD CONSTRAINT payment_p2022_01_staff_id_fkey
  FOREIGN KEY (staff_id) REFERENCES public.staff (staff_id);

CREATE INDEX idx_fk_payment_p2022_01_customer_id ON public.payment_p2022_01 (customer_id);

CREATE INDEX idx_fk_payment_p2022_01_staff_id ON public.payment_p2022_01 (staff_id);

CREATE INDEX payment_p2022_01_customer_id_idx ON public.payment_p2022_01 (customer_id);

ALTER TABLE public.payment_p2022_01 OWNER TO postgres;
