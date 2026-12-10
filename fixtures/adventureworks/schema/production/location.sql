CREATE TABLE production.location (
  locationid serial NOT NULL,
  name "Name" NOT NULL,
  costrate numeric DEFAULT 0.00 NOT NULL,
  availability numeric(8,2) DEFAULT 0.00 NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_Location_CostRate" CHECK (costrate >= 0.00),
  CONSTRAINT "CK_Location_Availability" CHECK (availability >= 0.00),
  CONSTRAINT "PK_Location_LocationID" PRIMARY KEY (locationid)
);

COMMENT ON TABLE production.location IS 'Product inventory and manufacturing locations.';
COMMENT ON COLUMN production.location.locationid IS 'Primary key for Location records.';
COMMENT ON COLUMN production.location.name IS 'Location description.';
COMMENT ON COLUMN production.location.costrate IS 'Standard hourly cost of the manufacturing location.';
COMMENT ON COLUMN production.location.availability IS 'Work capacity (in hours) of the manufacturing location.';
