CREATE TABLE person.address (
  addressid serial,
  addressline1 varchar(60) NOT NULL,
  addressline2 varchar(60),
  city varchar(30) NOT NULL,
  stateprovinceid integer NOT NULL,
  postalcode varchar(15) NOT NULL,
  spatiallocation bytea,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Address_AddressID" PRIMARY KEY (addressid)
);

ALTER TABLE person.address ADD CONSTRAINT "FK_Address_StateProvince_StateProvinceID"
  FOREIGN KEY (stateprovinceid) REFERENCES person.stateprovince (stateprovinceid);

COMMENT ON TABLE person.address IS 'Street address information for customers, employees, and vendors.';
COMMENT ON COLUMN person.address.addressid IS 'Primary key for Address records.';
COMMENT ON COLUMN person.address.addressline1 IS 'First street address line.';
COMMENT ON COLUMN person.address.addressline2 IS 'Second street address line.';
COMMENT ON COLUMN person.address.city IS 'Name of the city.';
COMMENT ON COLUMN person.address.stateprovinceid IS 'Unique identification number for the state or province. Foreign key to StateProvince table.';
COMMENT ON COLUMN person.address.postalcode IS 'Postal code for the street address.';
COMMENT ON COLUMN person.address.spatiallocation IS 'Latitude and longitude of this address.';
