CREATE TABLE sales.salestaxrate (
  salestaxrateid serial NOT NULL,
  stateprovinceid integer NOT NULL,
  taxtype smallint NOT NULL,
  taxrate numeric DEFAULT 0.00 NOT NULL,
  name "Name" NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesTaxRate_TaxType" CHECK (taxtype BETWEEN 1 AND 3),
  CONSTRAINT "PK_SalesTaxRate_SalesTaxRateID" PRIMARY KEY (salestaxrateid)
);

ALTER TABLE sales.salestaxrate ADD CONSTRAINT "FK_SalesTaxRate_StateProvince_StateProvinceID"
  FOREIGN KEY (stateprovinceid) REFERENCES person.stateprovince (stateprovinceid);

COMMENT ON TABLE sales.salestaxrate IS 'Tax rate lookup table.';
COMMENT ON COLUMN sales.salestaxrate.salestaxrateid IS 'Primary key for SalesTaxRate records.';
COMMENT ON COLUMN sales.salestaxrate.stateprovinceid IS 'State, province, or country/region the sales tax applies to.';
COMMENT ON COLUMN sales.salestaxrate.taxtype IS '1 = Tax applied to retail transactions, 2 = Tax applied to wholesale transactions, 3 = Tax applied to all sales (retail and wholesale) transactions.';
COMMENT ON COLUMN sales.salestaxrate.taxrate IS 'Tax rate amount.';
COMMENT ON COLUMN sales.salestaxrate.name IS 'Tax rate description.';
