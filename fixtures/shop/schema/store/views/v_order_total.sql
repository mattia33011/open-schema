CREATE VIEW store.v_order_total AS
  SELECT o.id, o.user_id, sum(i.quantity * i.unit_price) AS total
  FROM store."order" o JOIN store.order_item i ON i.order_id = o.id
  GROUP BY o.id, o.user_id;
