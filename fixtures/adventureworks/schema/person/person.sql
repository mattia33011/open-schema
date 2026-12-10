CREATE TABLE person.person (
  businessentityid integer NOT NULL,
  persontype char(2) NOT NULL,
  namestyle "NameStyle" DEFAULT false NOT NULL,
  title varchar(8),
  firstname "Name" NOT NULL,
  middlename "Name",
  lastname "Name" NOT NULL,
  suffix varchar(10),
  emailpromotion integer DEFAULT 0 NOT NULL,
  additionalcontactinfo xml,
  demographics xml,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_Person_EmailPromotion" CHECK (emailpromotion BETWEEN 0 AND 2),
  CONSTRAINT "CK_Person_PersonType" CHECK (persontype IS NULL OR upper(persontype) IN ('SC', 'VC', 'IN', 'EM', 'SP', 'GC')),
  CONSTRAINT "PK_Person_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE person.person ADD CONSTRAINT "FK_Person_BusinessEntity_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.businessentity (businessentityid);

COMMENT ON TABLE person.person IS 'Human beings involved with AdventureWorks: employees, customer contacts, and vendor contacts.';
COMMENT ON COLUMN person.person.businessentityid IS 'Primary key for Person records.';
COMMENT ON COLUMN person.person.persontype IS 'Primary type of person: SC = Store Contact, IN = Individual (retail) customer, SP = Sales person, EM = Employee (non-sales), VC = Vendor contact, GC = General contact';
COMMENT ON COLUMN person.person.namestyle IS '0 = The data in FirstName and LastName are stored in western style (first name, last name) order.  1 = Eastern style (last name, first name) order.';
COMMENT ON COLUMN person.person.title IS 'A courtesy title. For example, Mr. or Ms.';
COMMENT ON COLUMN person.person.firstname IS 'First name of the person.';
COMMENT ON COLUMN person.person.middlename IS 'Middle name or middle initial of the person.';
COMMENT ON COLUMN person.person.lastname IS 'Last name of the person.';
COMMENT ON COLUMN person.person.suffix IS 'Surname suffix. For example, Sr. or Jr.';
COMMENT ON COLUMN person.person.emailpromotion IS '0 = Contact does not wish to receive e-mail promotions, 1 = Contact does wish to receive e-mail promotions from AdventureWorks, 2 = Contact does wish to receive e-mail promotions from AdventureWorks and selected partners.';
COMMENT ON COLUMN person.person.additionalcontactinfo IS 'Additional contact information about the person stored in xml format.';
COMMENT ON COLUMN person.person.demographics IS 'Personal information such as hobbies, and income collected from online shoppers. Used for sales analysis.';
