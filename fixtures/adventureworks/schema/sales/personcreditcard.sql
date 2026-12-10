CREATE TABLE sales.personcreditcard (
  businessentityid integer NOT NULL,
  creditcardid integer NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_PersonCreditCard_BusinessEntityID_CreditCardID" PRIMARY KEY (businessentityid, creditcardid)
);

ALTER TABLE sales.personcreditcard ADD CONSTRAINT "FK_PersonCreditCard_Person_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.person (businessentityid);

ALTER TABLE sales.personcreditcard ADD CONSTRAINT "FK_PersonCreditCard_CreditCard_CreditCardID"
  FOREIGN KEY (creditcardid) REFERENCES sales.creditcard (creditcardid);

COMMENT ON TABLE sales.personcreditcard IS 'Cross-reference table mapping people to their credit card information in the CreditCard table.';
COMMENT ON COLUMN sales.personcreditcard.businessentityid IS 'Business entity identification number. Foreign key to Person.BusinessEntityID.';
COMMENT ON COLUMN sales.personcreditcard.creditcardid IS 'Credit card identification number. Foreign key to CreditCard.CreditCardID.';
