CREATE TABLE production.productlistpricehistory (
  productid integer NOT NULL,
  startdate timestamp NOT NULL,
  enddate timestamp,
  listprice numeric NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ProductListPriceHistory_EndDate" CHECK (enddate >= startdate OR enddate IS NULL),
  CONSTRAINT "CK_ProductListPriceHistory_ListPrice" CHECK (listprice > 0.00),
  CONSTRAINT "PK_ProductListPriceHistory_ProductID_StartDate" PRIMARY KEY (productid, startdate)
);

ALTER TABLE production.productlistpricehistory ADD CONSTRAINT "FK_ProductListPriceHistory_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE production.productlistpricehistory IS 'Changes in the list price of a product over time.';
COMMENT ON COLUMN production.productlistpricehistory.productid IS 'Product identification number. Foreign key to Product.ProductID';
COMMENT ON COLUMN production.productlistpricehistory.startdate IS 'List price start date.';
COMMENT ON COLUMN production.productlistpricehistory.enddate IS 'List price end date';
COMMENT ON COLUMN production.productlistpricehistory.listprice IS 'Product list price.';
