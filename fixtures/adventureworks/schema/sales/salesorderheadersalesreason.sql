CREATE TABLE sales.salesorderheadersalesreason (
  salesorderid integer NOT NULL,
  salesreasonid integer NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_SalesOrderHeaderSalesReason_SalesOrderID_SalesReasonID" PRIMARY KEY (salesorderid, salesreasonid)
);

ALTER TABLE sales.salesorderheadersalesreason ADD CONSTRAINT "FK_SalesOrderHeaderSalesReason_SalesReason_SalesReasonID"
  FOREIGN KEY (salesreasonid) REFERENCES sales.salesreason (salesreasonid);

ALTER TABLE sales.salesorderheadersalesreason ADD CONSTRAINT "FK_SalesOrderHeaderSalesReason_SalesOrderHeader_SalesOrderID"
  FOREIGN KEY (salesorderid) REFERENCES sales.salesorderheader (salesorderid) ON DELETE CASCADE;

COMMENT ON TABLE sales.salesorderheadersalesreason IS 'Cross-reference table mapping sales orders to sales reason codes.';
COMMENT ON COLUMN sales.salesorderheadersalesreason.salesorderid IS 'Primary key. Foreign key to SalesOrderHeader.SalesOrderID.';
COMMENT ON COLUMN sales.salesorderheadersalesreason.salesreasonid IS 'Primary key. Foreign key to SalesReason.SalesReasonID.';
