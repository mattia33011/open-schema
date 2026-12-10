CREATE TABLE sales.salespersonquotahistory (
  businessentityid integer NOT NULL,
  quotadate timestamp NOT NULL,
  salesquota numeric NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesPersonQuotaHistory_SalesQuota" CHECK (salesquota > 0.00),
  CONSTRAINT "PK_SalesPersonQuotaHistory_BusinessEntityID_QuotaDate" PRIMARY KEY (businessentityid, quotadate)
);

ALTER TABLE sales.salespersonquotahistory ADD CONSTRAINT "FK_SalesPersonQuotaHistory_SalesPerson_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES sales.salesperson (businessentityid);

COMMENT ON TABLE sales.salespersonquotahistory IS 'Sales performance tracking.';
COMMENT ON COLUMN sales.salespersonquotahistory.businessentityid IS 'Sales person identification number. Foreign key to SalesPerson.BusinessEntityID.';
COMMENT ON COLUMN sales.salespersonquotahistory.quotadate IS 'Sales quota date.';
COMMENT ON COLUMN sales.salespersonquotahistory.salesquota IS 'Sales quota amount.';
