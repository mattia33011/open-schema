CREATE FUNCTION store.touch_updated_at() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  NEW.updated_at := now(); -- keep this comment
  RETURN NEW;
END $$;
