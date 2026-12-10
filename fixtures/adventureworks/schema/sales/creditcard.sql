CREATE TABLE sales.creditcard (
  creditcardid serial NOT NULL,
  cardtype varchar(50) NOT NULL,
  cardnumber varchar(25) NOT NULL,
  expmonth smallint NOT NULL,
  expyear smallint NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_CreditCard_CreditCardID" PRIMARY KEY (creditcardid)
);

COMMENT ON TABLE sales.creditcard IS 'Customer credit card information.';
COMMENT ON COLUMN sales.creditcard.creditcardid IS 'Primary key for CreditCard records.';
COMMENT ON COLUMN sales.creditcard.cardtype IS 'Credit card name.';
COMMENT ON COLUMN sales.creditcard.cardnumber IS 'Credit card number.';
COMMENT ON COLUMN sales.creditcard.expmonth IS 'Credit card expiration month.';
COMMENT ON COLUMN sales.creditcard.expyear IS 'Credit card expiration year.';
