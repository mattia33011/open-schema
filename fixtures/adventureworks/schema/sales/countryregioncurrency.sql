CREATE TABLE sales.countryregioncurrency (
  countryregioncode varchar(3) NOT NULL,
  currencycode char(3) NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_CountryRegionCurrency_CountryRegionCode_CurrencyCode" PRIMARY KEY (countryregioncode, currencycode)
);

ALTER TABLE sales.countryregioncurrency ADD CONSTRAINT "FK_CountryRegionCurrency_CountryRegion_CountryRegionCode"
  FOREIGN KEY (countryregioncode) REFERENCES person.countryregion (countryregioncode);

ALTER TABLE sales.countryregioncurrency ADD CONSTRAINT "FK_CountryRegionCurrency_Currency_CurrencyCode"
  FOREIGN KEY (currencycode) REFERENCES sales.currency (currencycode);

COMMENT ON TABLE sales.countryregioncurrency IS 'Cross-reference table mapping ISO currency codes to a country or region.';
COMMENT ON COLUMN sales.countryregioncurrency.countryregioncode IS 'ISO code for countries and regions. Foreign key to CountryRegion.CountryRegionCode.';
COMMENT ON COLUMN sales.countryregioncurrency.currencycode IS 'ISO standard currency code. Foreign key to Currency.CurrencyCode.';
