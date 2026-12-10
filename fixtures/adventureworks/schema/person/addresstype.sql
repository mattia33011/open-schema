CREATE TABLE person.addresstype (
  addresstypeid serial,
  name "Name" NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_AddressType_AddressTypeID" PRIMARY KEY (addresstypeid)
);

COMMENT ON TABLE person.addresstype IS 'Types of addresses stored in the Address table.';
COMMENT ON COLUMN person.addresstype.addresstypeid IS 'Primary key for AddressType records.';
COMMENT ON COLUMN person.addresstype.name IS 'Address type description. For example, Billing, Home, or Shipping.';
