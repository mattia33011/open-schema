CREATE TABLE sales.salesorderdetail (
  salesorderid integer NOT NULL,
  salesorderdetailid serial NOT NULL,
  carriertrackingnumber varchar(25),
  orderqty smallint NOT NULL,
  productid integer NOT NULL,
  specialofferid integer NOT NULL,
  unitprice numeric NOT NULL,
  unitpricediscount numeric DEFAULT 0.0 NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesOrderDetail_OrderQty" CHECK (orderqty > 0),
  CONSTRAINT "CK_SalesOrderDetail_UnitPrice" CHECK (unitprice >= 0.00),
  CONSTRAINT "CK_SalesOrderDetail_UnitPriceDiscount" CHECK (unitpricediscount >= 0.00),
  CONSTRAINT "PK_SalesOrderDetail_SalesOrderID_SalesOrderDetailID" PRIMARY KEY (salesorderid, salesorderdetailid)
);

ALTER TABLE sales.salesorderdetail ADD CONSTRAINT "FK_SalesOrderDetail_SalesOrderHeader_SalesOrderID"
  FOREIGN KEY (salesorderid) REFERENCES sales.salesorderheader (salesorderid) ON DELETE CASCADE;

ALTER TABLE sales.salesorderdetail ADD CONSTRAINT "FK_SalesOrderDetail_SpecialOfferProduct_SpecialOfferIDProductID"
  FOREIGN KEY (specialofferid, productid) REFERENCES sales.specialofferproduct (specialofferid, productid);

COMMENT ON TABLE sales.salesorderdetail IS 'Individual products associated with a specific sales order. See SalesOrderHeader.';
COMMENT ON COLUMN sales.salesorderdetail.salesorderid IS 'Primary key. Foreign key to SalesOrderHeader.SalesOrderID.';
COMMENT ON COLUMN sales.salesorderdetail.salesorderdetailid IS 'Primary key. One incremental unique number per product sold.';
COMMENT ON COLUMN sales.salesorderdetail.carriertrackingnumber IS 'Shipment tracking number supplied by the shipper.';
COMMENT ON COLUMN sales.salesorderdetail.orderqty IS 'Quantity ordered per product.';
COMMENT ON COLUMN sales.salesorderdetail.productid IS 'Product sold to customer. Foreign key to Product.ProductID.';
COMMENT ON COLUMN sales.salesorderdetail.specialofferid IS 'Promotional code. Foreign key to SpecialOffer.SpecialOfferID.';
COMMENT ON COLUMN sales.salesorderdetail.unitprice IS 'Selling price of a single product.';
COMMENT ON COLUMN sales.salesorderdetail.unitpricediscount IS 'Discount amount.';
