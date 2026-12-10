CREATE TABLE production.culture (
  cultureid char(6) NOT NULL,
  name "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Culture_CultureID" PRIMARY KEY (cultureid)
);

COMMENT ON TABLE production.culture IS 'Lookup table containing the languages in which some AdventureWorks data is stored.';
COMMENT ON COLUMN production.culture.cultureid IS 'Primary key for Culture records.';
COMMENT ON COLUMN production.culture.name IS 'Culture description.';
