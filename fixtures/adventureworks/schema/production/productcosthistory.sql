CREATE TABLE production.productcosthistory (
  productid integer NOT NULL,
  startdate timestamp NOT NULL,
  enddate timestamp,
  standardcost numeric NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ProductCostHistory_EndDate" CHECK (enddate >= startdate OR enddate IS NULL),
  CONSTRAINT "CK_ProductCostHistory_StandardCost" CHECK (standardcost >= 0.00),
  CONSTRAINT "PK_ProductCostHistory_ProductID_StartDate" PRIMARY KEY (productid, startdate)
);

ALTER TABLE production.productcosthistory ADD CONSTRAINT "FK_ProductCostHistory_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE production.productcosthistory IS 'Changes in the cost of a product over time.';
COMMENT ON COLUMN production.productcosthistory.productid IS 'Product identification number. Foreign key to Product.ProductID';
COMMENT ON COLUMN production.productcosthistory.startdate IS 'Product cost start date.';
COMMENT ON COLUMN production.productcosthistory.enddate IS 'Product cost end date.';
COMMENT ON COLUMN production.productcosthistory.standardcost IS 'Standard cost of the product.';
