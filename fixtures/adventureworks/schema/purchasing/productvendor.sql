CREATE TABLE purchasing.productvendor (
  productid integer NOT NULL,
  businessentityid integer NOT NULL,
  averageleadtime integer NOT NULL,
  standardprice numeric NOT NULL,
  lastreceiptcost numeric,
  lastreceiptdate timestamp,
  minorderqty integer NOT NULL,
  maxorderqty integer NOT NULL,
  onorderqty integer,
  unitmeasurecode char(3) NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ProductVendor_AverageLeadTime" CHECK (averageleadtime >= 1),
  CONSTRAINT "CK_ProductVendor_StandardPrice" CHECK (standardprice > 0.00),
  CONSTRAINT "CK_ProductVendor_LastReceiptCost" CHECK (lastreceiptcost > 0.00),
  CONSTRAINT "CK_ProductVendor_MinOrderQty" CHECK (minorderqty >= 1),
  CONSTRAINT "CK_ProductVendor_MaxOrderQty" CHECK (maxorderqty >= 1),
  CONSTRAINT "CK_ProductVendor_OnOrderQty" CHECK (onorderqty >= 0),
  CONSTRAINT "PK_ProductVendor_ProductID_BusinessEntityID" PRIMARY KEY (productid, businessentityid)
);

ALTER TABLE purchasing.productvendor ADD CONSTRAINT "FK_ProductVendor_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE purchasing.productvendor ADD CONSTRAINT "FK_ProductVendor_UnitMeasure_UnitMeasureCode"
  FOREIGN KEY (unitmeasurecode) REFERENCES production.unitmeasure (unitmeasurecode);

ALTER TABLE purchasing.productvendor ADD CONSTRAINT "FK_ProductVendor_Vendor_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES purchasing.vendor (businessentityid);

COMMENT ON TABLE purchasing.productvendor IS 'Cross-reference table mapping vendors with the products they supply.';
COMMENT ON COLUMN purchasing.productvendor.productid IS 'Primary key. Foreign key to Product.ProductID.';
COMMENT ON COLUMN purchasing.productvendor.businessentityid IS 'Primary key. Foreign key to Vendor.BusinessEntityID.';
COMMENT ON COLUMN purchasing.productvendor.averageleadtime IS 'The average span of time (in days) between placing an order with the vendor and receiving the purchased product.';
COMMENT ON COLUMN purchasing.productvendor.standardprice IS 'The vendor''s usual selling price.';
COMMENT ON COLUMN purchasing.productvendor.lastreceiptcost IS 'The selling price when last purchased.';
COMMENT ON COLUMN purchasing.productvendor.lastreceiptdate IS 'Date the product was last received by the vendor.';
COMMENT ON COLUMN purchasing.productvendor.minorderqty IS 'The maximum quantity that should be ordered.';
COMMENT ON COLUMN purchasing.productvendor.maxorderqty IS 'The minimum quantity that should be ordered.';
COMMENT ON COLUMN purchasing.productvendor.onorderqty IS 'The quantity currently on order.';
COMMENT ON COLUMN purchasing.productvendor.unitmeasurecode IS 'The product''s unit of measure.';
