CREATE TABLE production.illustration (
  illustrationid serial NOT NULL,
  diagram xml,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Illustration_IllustrationID" PRIMARY KEY (illustrationid)
);

COMMENT ON TABLE production.illustration IS 'Bicycle assembly diagrams.';
COMMENT ON COLUMN production.illustration.illustrationid IS 'Primary key for Illustration records.';
COMMENT ON COLUMN production.illustration.diagram IS 'Illustrations used in manufacturing instructions. Stored as XML.';
