CREATE TABLE production.scrapreason (
  scrapreasonid serial NOT NULL,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ScrapReason_ScrapReasonID" PRIMARY KEY (scrapreasonid)
);

COMMENT ON TABLE production.scrapreason IS 'Manufacturing failure reasons lookup table.';
COMMENT ON COLUMN production.scrapreason.scrapreasonid IS 'Primary key for ScrapReason records.';
COMMENT ON COLUMN production.scrapreason.name IS 'Failure description.';
