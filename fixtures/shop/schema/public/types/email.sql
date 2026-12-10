CREATE DOMAIN public.email AS text CHECK (VALUE ~ '^[^@]+@[^@]+$');
