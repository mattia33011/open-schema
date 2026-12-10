CREATE TABLE person.contacttype (
  contacttypeid serial,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ContactType_ContactTypeID" PRIMARY KEY (contacttypeid)
);

COMMENT ON TABLE person.contacttype IS 'Lookup table containing the types of business entity contacts.';
COMMENT ON COLUMN person.contacttype.contacttypeid IS 'Primary key for ContactType records.';
COMMENT ON COLUMN person.contacttype.name IS 'Contact type description.';
