CREATE TABLE person.stateprovince (
  stateprovinceid serial,
  stateprovincecode char(3) NOT NULL,
  countryregioncode varchar(3) NOT NULL,
  isonlystateprovinceflag "Flag" DEFAULT true NOT NULL,
  name "Name" NOT NULL,
  territoryid integer NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_StateProvince_StateProvinceID" PRIMARY KEY (stateprovinceid)
);

ALTER TABLE person.stateprovince ADD CONSTRAINT "FK_StateProvince_CountryRegion_CountryRegionCode"
  FOREIGN KEY (countryregioncode) REFERENCES person.countryregion (countryregioncode);

ALTER TABLE person.stateprovince ADD CONSTRAINT "FK_StateProvince_SalesTerritory_TerritoryID"
  FOREIGN KEY (territoryid) REFERENCES sales.salesterritory (territoryid);

COMMENT ON TABLE person.stateprovince IS 'State and province lookup table.';
COMMENT ON COLUMN person.stateprovince.stateprovinceid IS 'Primary key for StateProvince records.';
COMMENT ON COLUMN person.stateprovince.stateprovincecode IS 'ISO standard state or province code.';
COMMENT ON COLUMN person.stateprovince.countryregioncode IS 'ISO standard country or region code. Foreign key to CountryRegion.CountryRegionCode.';
COMMENT ON COLUMN person.stateprovince.isonlystateprovinceflag IS '0 = StateProvinceCode exists. 1 = StateProvinceCode unavailable, using CountryRegionCode.';
COMMENT ON COLUMN person.stateprovince.name IS 'State or province description.';
COMMENT ON COLUMN person.stateprovince.territoryid IS 'ID of the territory in which the state or province is located. Foreign key to SalesTerritory.SalesTerritoryID.';
