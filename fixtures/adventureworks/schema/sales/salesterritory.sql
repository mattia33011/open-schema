CREATE TABLE sales.salesterritory (
  territoryid serial NOT NULL,
  name "Name" NOT NULL,
  countryregioncode varchar(3) NOT NULL,
  "group" varchar(50) NOT NULL,
  salesytd numeric DEFAULT 0.00 NOT NULL,
  saleslastyear numeric DEFAULT 0.00 NOT NULL,
  costytd numeric DEFAULT 0.00 NOT NULL,
  costlastyear numeric DEFAULT 0.00 NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesTerritory_SalesYTD" CHECK (salesytd >= 0.00),
  CONSTRAINT "CK_SalesTerritory_SalesLastYear" CHECK (saleslastyear >= 0.00),
  CONSTRAINT "CK_SalesTerritory_CostYTD" CHECK (costytd >= 0.00),
  CONSTRAINT "CK_SalesTerritory_CostLastYear" CHECK (costlastyear >= 0.00),
  CONSTRAINT "PK_SalesTerritory_TerritoryID" PRIMARY KEY (territoryid)
);

ALTER TABLE sales.salesterritory ADD CONSTRAINT "FK_SalesTerritory_CountryRegion_CountryRegionCode"
  FOREIGN KEY (countryregioncode) REFERENCES person.countryregion (countryregioncode);

COMMENT ON TABLE sales.salesterritory IS 'Sales territory lookup table.';
COMMENT ON COLUMN sales.salesterritory.territoryid IS 'Primary key for SalesTerritory records.';
COMMENT ON COLUMN sales.salesterritory.name IS 'Sales territory description';
COMMENT ON COLUMN sales.salesterritory.countryregioncode IS 'ISO standard country or region code. Foreign key to CountryRegion.CountryRegionCode.';
COMMENT ON COLUMN sales.salesterritory."group" IS 'Geographic area to which the sales territory belong.';
COMMENT ON COLUMN sales.salesterritory.salesytd IS 'Sales in the territory year to date.';
COMMENT ON COLUMN sales.salesterritory.saleslastyear IS 'Sales in the territory the previous year.';
COMMENT ON COLUMN sales.salesterritory.costytd IS 'Business costs in the territory year to date.';
COMMENT ON COLUMN sales.salesterritory.costlastyear IS 'Business costs in the territory the previous year.';
