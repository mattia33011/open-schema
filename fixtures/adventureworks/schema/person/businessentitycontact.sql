CREATE TABLE person.businessentitycontact (
  businessentityid integer NOT NULL,
  personid integer NOT NULL,
  contacttypeid integer NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_BusinessEntityContact_BusinessEntityID_PersonID_ContactTypeI" PRIMARY KEY (businessentityid, personid, contacttypeid)
);

ALTER TABLE person.businessentitycontact ADD CONSTRAINT "FK_BusinessEntityContact_Person_PersonID"
  FOREIGN KEY (personid) REFERENCES person.person (businessentityid);

ALTER TABLE person.businessentitycontact ADD CONSTRAINT "FK_BusinessEntityContact_ContactType_ContactTypeID"
  FOREIGN KEY (contacttypeid) REFERENCES person.contacttype (contacttypeid);

ALTER TABLE person.businessentitycontact ADD CONSTRAINT "FK_BusinessEntityContact_BusinessEntity_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.businessentity (businessentityid);

COMMENT ON TABLE person.businessentitycontact IS 'Cross-reference table mapping stores, vendors, and employees to people';
COMMENT ON COLUMN person.businessentitycontact.businessentityid IS 'Primary key. Foreign key to BusinessEntity.BusinessEntityID.';
COMMENT ON COLUMN person.businessentitycontact.personid IS 'Primary key. Foreign key to Person.BusinessEntityID.';
COMMENT ON COLUMN person.businessentitycontact.contacttypeid IS 'Primary key.  Foreign key to ContactType.ContactTypeID.';
