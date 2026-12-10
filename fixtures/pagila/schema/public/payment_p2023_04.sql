CREATE TABLE public.payment_p2023_04 (
  payment_id integer DEFAULT nextval('public.payment_payment_id_seq'::regclass) NOT NULL,
  customer_id integer NOT NULL,
  staff_id integer NOT NULL,
  rental_id integer NOT NULL,
  amount numeric(5,2) NOT NULL,
  payment_date timestamptz NOT NULL,
  uuid uuid DEFAULT uuidv7() NOT NULL
);

ALTER TABLE public.payment_p2023_04 OWNER TO postgres;
