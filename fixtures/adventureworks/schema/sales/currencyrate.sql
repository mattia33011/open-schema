CREATE TABLE sales.currencyrate (
  currencyrateid serial NOT NULL,
  currencyratedate timestamp NOT NULL,
  fromcurrencycode char(3) NOT NULL,
  tocurrencycode char(3) NOT NULL,
  averagerate numeric NOT NULL,
  endofdayrate numeric NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_CurrencyRate_CurrencyRateID" PRIMARY KEY (currencyrateid)
);

ALTER TABLE sales.currencyrate ADD CONSTRAINT "FK_CurrencyRate_Currency_FromCurrencyCode"
  FOREIGN KEY (fromcurrencycode) REFERENCES sales.currency (currencycode);

ALTER TABLE sales.currencyrate ADD CONSTRAINT "FK_CurrencyRate_Currency_ToCurrencyCode"
  FOREIGN KEY (tocurrencycode) REFERENCES sales.currency (currencycode);

COMMENT ON TABLE sales.currencyrate IS 'Currency exchange rates.';
COMMENT ON COLUMN sales.currencyrate.currencyrateid IS 'Primary key for CurrencyRate records.';
COMMENT ON COLUMN sales.currencyrate.currencyratedate IS 'Date and time the exchange rate was obtained.';
COMMENT ON COLUMN sales.currencyrate.fromcurrencycode IS 'Exchange rate was converted from this currency code.';
COMMENT ON COLUMN sales.currencyrate.tocurrencycode IS 'Exchange rate was converted to this currency code.';
COMMENT ON COLUMN sales.currencyrate.averagerate IS 'Average exchange rate for the day.';
COMMENT ON COLUMN sales.currencyrate.endofdayrate IS 'Final exchange rate for the day.';
