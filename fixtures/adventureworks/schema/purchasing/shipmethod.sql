CREATE TABLE purchasing.shipmethod (
  shipmethodid serial NOT NULL,
  name "Name" NOT NULL,
  shipbase numeric DEFAULT 0.00 NOT NULL,
  shiprate numeric DEFAULT 0.00 NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ShipMethod_ShipBase" CHECK (shipbase > 0.00),
  CONSTRAINT "CK_ShipMethod_ShipRate" CHECK (shiprate > 0.00),
  CONSTRAINT "PK_ShipMethod_ShipMethodID" PRIMARY KEY (shipmethodid)
);

COMMENT ON TABLE purchasing.shipmethod IS 'Shipping company lookup table.';
COMMENT ON COLUMN purchasing.shipmethod.shipmethodid IS 'Primary key for ShipMethod records.';
COMMENT ON COLUMN purchasing.shipmethod.name IS 'Shipping company name.';
COMMENT ON COLUMN purchasing.shipmethod.shipbase IS 'Minimum shipping charge.';
COMMENT ON COLUMN purchasing.shipmethod.shiprate IS 'Shipping charge per pound.';
