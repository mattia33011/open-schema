CREATE TABLE person.businessentityaddress (
  businessentityid integer NOT NULL,
  addressid integer NOT NULL,
  addresstypeid integer NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_BusinessEntityAddress_BusinessEntityID_AddressID_AddressType" PRIMARY KEY (businessentityid, addressid, addresstypeid)
);

ALTER TABLE person.businessentityaddress ADD CONSTRAINT "FK_BusinessEntityAddress_Address_AddressID"
  FOREIGN KEY (addressid) REFERENCES person.address (addressid);

ALTER TABLE person.businessentityaddress ADD CONSTRAINT "FK_BusinessEntityAddress_AddressType_AddressTypeID"
  FOREIGN KEY (addresstypeid) REFERENCES person.addresstype (addresstypeid);

ALTER TABLE person.businessentityaddress ADD CONSTRAINT "FK_BusinessEntityAddress_BusinessEntity_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.businessentity (businessentityid);

COMMENT ON TABLE person.businessentityaddress IS 'Cross-reference table mapping customers, vendors, and employees to their addresses.';
COMMENT ON COLUMN person.businessentityaddress.businessentityid IS 'Primary key. Foreign key to BusinessEntity.BusinessEntityID.';
COMMENT ON COLUMN person.businessentityaddress.addressid IS 'Primary key. Foreign key to Address.AddressID.';
COMMENT ON COLUMN person.businessentityaddress.addresstypeid IS 'Primary key. Foreign key to AddressType.AddressTypeID.';
