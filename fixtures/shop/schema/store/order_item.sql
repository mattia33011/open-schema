CREATE TABLE store.order_item (
  order_id bigint NOT NULL,
  product_id bigint NOT NULL,
  quantity integer DEFAULT 1 NOT NULL,
  unit_price numeric(10,2) NOT NULL,
  CONSTRAINT order_item_quantity_check CHECK (quantity > 0),
  CONSTRAINT order_item_pkey PRIMARY KEY (order_id, product_id)
);

ALTER TABLE store.order_item ADD CONSTRAINT order_item_order_id_fkey
  FOREIGN KEY (order_id) REFERENCES store."order" (id) ON DELETE CASCADE;

ALTER TABLE store.order_item ADD CONSTRAINT order_item_product_id_fkey
  FOREIGN KEY (product_id) REFERENCES store.product (id);
