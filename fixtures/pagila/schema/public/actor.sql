CREATE TABLE public.actor (
  actor_id integer DEFAULT nextval('public.actor_actor_id_seq'::regclass) NOT NULL,
  first_name text NOT NULL,
  last_name text NOT NULL,
  last_update timestamptz DEFAULT now() NOT NULL,
  CONSTRAINT actor_pkey PRIMARY KEY (actor_id)
);

CREATE INDEX idx_actor_last_name ON public.actor (last_name);

ALTER TABLE public.actor OWNER TO postgres;

CREATE TRIGGER last_updated BEFORE UPDATE ON public.actor FOR EACH ROW EXECUTE FUNCTION public.last_updated();
