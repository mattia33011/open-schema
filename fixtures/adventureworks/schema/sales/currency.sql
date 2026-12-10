CREATE TABLE sales.currency (
  currencycode char(3) NOT NULL,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Currency_CurrencyCode" PRIMARY KEY (currencycode)
);

COMMENT ON TABLE sales.currency IS 'Lookup table containing standard ISO currencies.';
COMMENT ON COLUMN sales.currency.currencycode IS 'The ISO code for the Currency.';
COMMENT ON COLUMN sales.currency.name IS 'Currency name.';
