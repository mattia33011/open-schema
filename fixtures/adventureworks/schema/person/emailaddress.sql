CREATE TABLE person.emailaddress (
  businessentityid integer NOT NULL,
  emailaddressid serial,
  emailaddress varchar(50),
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_EmailAddress_BusinessEntityID_EmailAddressID" PRIMARY KEY (businessentityid, emailaddressid)
);

ALTER TABLE person.emailaddress ADD CONSTRAINT "FK_EmailAddress_Person_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.person (businessentityid);

COMMENT ON TABLE person.emailaddress IS 'Where to send a person email.';
COMMENT ON COLUMN person.emailaddress.businessentityid IS 'Primary key. Person associated with this email address.  Foreign key to Person.BusinessEntityID';
COMMENT ON COLUMN person.emailaddress.emailaddressid IS 'Primary key. ID of this email address.';
COMMENT ON COLUMN person.emailaddress.emailaddress IS 'E-mail address for the person.';
