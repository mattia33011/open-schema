CREATE TABLE sales.shoppingcartitem (
  shoppingcartitemid serial NOT NULL,
  shoppingcartid varchar(50) NOT NULL,
  quantity integer DEFAULT 1 NOT NULL,
  productid integer NOT NULL,
  datecreated timestamp DEFAULT now() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ShoppingCartItem_Quantity" CHECK (quantity >= 1),
  CONSTRAINT "PK_ShoppingCartItem_ShoppingCartItemID" PRIMARY KEY (shoppingcartitemid)
);

ALTER TABLE sales.shoppingcartitem ADD CONSTRAINT "FK_ShoppingCartItem_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE sales.shoppingcartitem IS 'Contains online customer orders until the order is submitted or cancelled.';
COMMENT ON COLUMN sales.shoppingcartitem.shoppingcartitemid IS 'Primary key for ShoppingCartItem records.';
COMMENT ON COLUMN sales.shoppingcartitem.shoppingcartid IS 'Shopping cart identification number.';
COMMENT ON COLUMN sales.shoppingcartitem.quantity IS 'Product quantity ordered.';
COMMENT ON COLUMN sales.shoppingcartitem.productid IS 'Product ordered. Foreign key to Product.ProductID.';
COMMENT ON COLUMN sales.shoppingcartitem.datecreated IS 'Date the time the record was created.';
