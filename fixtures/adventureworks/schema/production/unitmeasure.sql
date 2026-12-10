CREATE TABLE production.unitmeasure (
  unitmeasurecode char(3) NOT NULL,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_UnitMeasure_UnitMeasureCode" PRIMARY KEY (unitmeasurecode)
);

COMMENT ON TABLE production.unitmeasure IS 'Unit of measure lookup table.';
COMMENT ON COLUMN production.unitmeasure.unitmeasurecode IS 'Primary key.';
COMMENT ON COLUMN production.unitmeasure.name IS 'Unit of measure description.';
