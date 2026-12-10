-- @flag yellow FK circolare con user
CREATE TABLE public.address (
  id bigint GENERATED ALWAYS AS IDENTITY,
  user_id bigint NOT NULL,
  line1 varchar(200) NOT NULL,
  city varchar(100) NOT NULL,
  country char(2) NOT NULL,
  CONSTRAINT address_pkey PRIMARY KEY (id),
  CONSTRAINT address_country_check CHECK (country = upper(country))
);

ALTER TABLE public.address ADD CONSTRAINT address_user_fkey
  FOREIGN KEY (user_id) REFERENCES public."user" (id) ON DELETE CASCADE;
