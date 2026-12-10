CREATE TABLE person.password (
  businessentityid integer NOT NULL,
  passwordhash varchar(128) NOT NULL,
  passwordsalt varchar(10) NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Password_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE person.password ADD CONSTRAINT "FK_Password_Person_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.person (businessentityid);

COMMENT ON TABLE person.password IS 'One way hashed authentication information';
COMMENT ON COLUMN person.password.passwordhash IS 'Password for the e-mail account.';
COMMENT ON COLUMN person.password.passwordsalt IS 'Random value concatenated with the password string before the password is hashed.';
