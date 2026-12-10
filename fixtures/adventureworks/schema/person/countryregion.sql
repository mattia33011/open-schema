CREATE TABLE person.countryregion (
  countryregioncode varchar(3) NOT NULL,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_CountryRegion_CountryRegionCode" PRIMARY KEY (countryregioncode)
);

COMMENT ON TABLE person.countryregion IS 'Lookup table containing the ISO standard codes for countries and regions.';
COMMENT ON COLUMN person.countryregion.countryregioncode IS 'ISO standard code for countries and regions.';
COMMENT ON COLUMN person.countryregion.name IS 'Country or region name.';
