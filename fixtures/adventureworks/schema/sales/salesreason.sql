CREATE TABLE sales.salesreason (
  salesreasonid serial NOT NULL,
  name "Name" NOT NULL,
  reasontype "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_SalesReason_SalesReasonID" PRIMARY KEY (salesreasonid)
);

COMMENT ON TABLE sales.salesreason IS 'Lookup table of customer purchase reasons.';
COMMENT ON COLUMN sales.salesreason.salesreasonid IS 'Primary key for SalesReason records.';
COMMENT ON COLUMN sales.salesreason.name IS 'Sales reason description.';
COMMENT ON COLUMN sales.salesreason.reasontype IS 'Category the sales reason belongs to.';
