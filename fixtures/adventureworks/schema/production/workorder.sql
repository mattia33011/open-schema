CREATE TABLE production.workorder (
  workorderid serial NOT NULL,
  productid integer NOT NULL,
  orderqty integer NOT NULL,
  scrappedqty smallint NOT NULL,
  startdate timestamp NOT NULL,
  enddate timestamp,
  duedate timestamp NOT NULL,
  scrapreasonid smallint,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_WorkOrder_OrderQty" CHECK (orderqty > 0),
  CONSTRAINT "CK_WorkOrder_ScrappedQty" CHECK (scrappedqty >= 0),
  CONSTRAINT "CK_WorkOrder_EndDate" CHECK (enddate >= startdate OR enddate IS NULL),
  CONSTRAINT "PK_WorkOrder_WorkOrderID" PRIMARY KEY (workorderid)
);

ALTER TABLE production.workorder ADD CONSTRAINT "FK_WorkOrder_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE production.workorder ADD CONSTRAINT "FK_WorkOrder_ScrapReason_ScrapReasonID"
  FOREIGN KEY (scrapreasonid) REFERENCES production.scrapreason (scrapreasonid);

COMMENT ON TABLE production.workorder IS 'Manufacturing work orders.';
COMMENT ON COLUMN production.workorder.workorderid IS 'Primary key for WorkOrder records.';
COMMENT ON COLUMN production.workorder.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.workorder.orderqty IS 'Product quantity to build.';
COMMENT ON COLUMN production.workorder.scrappedqty IS 'Quantity that failed inspection.';
COMMENT ON COLUMN production.workorder.startdate IS 'Work order start date.';
COMMENT ON COLUMN production.workorder.enddate IS 'Work order end date.';
COMMENT ON COLUMN production.workorder.duedate IS 'Work order due date.';
COMMENT ON COLUMN production.workorder.scrapreasonid IS 'Reason for inspection failure.';
