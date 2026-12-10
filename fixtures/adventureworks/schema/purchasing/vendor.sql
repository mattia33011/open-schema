CREATE TABLE purchasing.vendor (
  businessentityid integer NOT NULL,
  accountnumber "AccountNumber" NOT NULL,
  name "Name" NOT NULL,
  creditrating smallint NOT NULL,
  preferredvendorstatus "Flag" DEFAULT true NOT NULL,
  activeflag "Flag" DEFAULT true NOT NULL,
  purchasingwebserviceurl varchar(1024),
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_Vendor_CreditRating" CHECK (creditrating BETWEEN 1 AND 5),
  CONSTRAINT "PK_Vendor_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE purchasing.vendor ADD CONSTRAINT "FK_Vendor_BusinessEntity_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.businessentity (businessentityid);

COMMENT ON TABLE purchasing.vendor IS 'Companies from whom Adventure Works Cycles purchases parts or other goods.';
COMMENT ON COLUMN purchasing.vendor.businessentityid IS 'Primary key for Vendor records.  Foreign key to BusinessEntity.BusinessEntityID';
COMMENT ON COLUMN purchasing.vendor.accountnumber IS 'Vendor account (identification) number.';
COMMENT ON COLUMN purchasing.vendor.name IS 'Company name.';
COMMENT ON COLUMN purchasing.vendor.creditrating IS '1 = Superior, 2 = Excellent, 3 = Above average, 4 = Average, 5 = Below average';
COMMENT ON COLUMN purchasing.vendor.preferredvendorstatus IS '0 = Do not use if another vendor is available. 1 = Preferred over other vendors supplying the same product.';
COMMENT ON COLUMN purchasing.vendor.activeflag IS '0 = Vendor no longer used. 1 = Vendor is actively used.';
COMMENT ON COLUMN purchasing.vendor.purchasingwebserviceurl IS 'Vendor URL.';
