CREATE TABLE person.personphone (
  businessentityid integer NOT NULL,
  phonenumber "Phone" NOT NULL,
  phonenumbertypeid integer NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_PersonPhone_BusinessEntityID_PhoneNumber_PhoneNumberTypeID" PRIMARY KEY (businessentityid, phonenumber, phonenumbertypeid)
);

ALTER TABLE person.personphone ADD CONSTRAINT "FK_PersonPhone_Person_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.person (businessentityid);

ALTER TABLE person.personphone ADD CONSTRAINT "FK_PersonPhone_PhoneNumberType_PhoneNumberTypeID"
  FOREIGN KEY (phonenumbertypeid) REFERENCES person.phonenumbertype (phonenumbertypeid);

COMMENT ON TABLE person.personphone IS 'Telephone number and type of a person.';
COMMENT ON COLUMN person.personphone.businessentityid IS 'Business entity identification number. Foreign key to Person.BusinessEntityID.';
COMMENT ON COLUMN person.personphone.phonenumber IS 'Telephone number identification number.';
COMMENT ON COLUMN person.personphone.phonenumbertypeid IS 'Kind of phone number. Foreign key to PhoneNumberType.PhoneNumberTypeID.';
