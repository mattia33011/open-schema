CREATE TABLE person.phonenumbertype (
  phonenumbertypeid serial,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_PhoneNumberType_PhoneNumberTypeID" PRIMARY KEY (phonenumbertypeid)
);

COMMENT ON TABLE person.phonenumbertype IS 'Type of phone number of a person.';
COMMENT ON COLUMN person.phonenumbertype.phonenumbertypeid IS 'Primary key for telephone number type records.';
COMMENT ON COLUMN person.phonenumbertype.name IS 'Name of the telephone number type';
