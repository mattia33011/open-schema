CREATE VIEW public.v_big_spender AS
  SELECT u.id, u.full_name, t.total FROM public."user" u JOIN store.v_order_total t ON t.user_id = u.id WHERE t.total > 1000;
