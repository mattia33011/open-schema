CREATE TABLE production.document (
  title varchar(50) NOT NULL,
  owner integer NOT NULL,
  folderflag "Flag" DEFAULT false NOT NULL,
  filename varchar(400) NOT NULL,
  fileextension varchar(8),
  revision char(5) NOT NULL,
  changenumber integer DEFAULT 0 NOT NULL,
  status smallint NOT NULL,
  documentsummary text,
  document bytea,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  documentnode varchar DEFAULT '/',
  CONSTRAINT document_rowguid_key UNIQUE (rowguid),
  CONSTRAINT "CK_Document_Status" CHECK (status BETWEEN 1 AND 3),
  CONSTRAINT "PK_Document_DocumentNode" PRIMARY KEY (documentnode)
);

ALTER TABLE production.document ADD CONSTRAINT "FK_Document_Employee_Owner"
  FOREIGN KEY (owner) REFERENCES humanresources.employee (businessentityid);

COMMENT ON TABLE production.document IS 'Product maintenance documents.';
COMMENT ON COLUMN production.document.title IS 'Title of the document.';
COMMENT ON COLUMN production.document.owner IS 'Employee who controls the document.  Foreign key to Employee.BusinessEntityID';
COMMENT ON COLUMN production.document.folderflag IS '0 = This is a folder, 1 = This is a document.';
COMMENT ON COLUMN production.document.filename IS 'File name of the document';
COMMENT ON COLUMN production.document.fileextension IS 'File extension indicating the document type. For example, .doc or .txt.';
COMMENT ON COLUMN production.document.revision IS 'Revision number of the document.';
COMMENT ON COLUMN production.document.changenumber IS 'Engineering change approval number.';
COMMENT ON COLUMN production.document.status IS '1 = Pending approval, 2 = Approved, 3 = Obsolete';
COMMENT ON COLUMN production.document.documentsummary IS 'Document abstract.';
COMMENT ON COLUMN production.document.document IS 'Complete document.';
COMMENT ON COLUMN production.document.rowguid IS 'ROWGUIDCOL number uniquely identifying the record. Required for FileStream.';
COMMENT ON COLUMN production.document.documentnode IS 'Primary key for Document records.';
