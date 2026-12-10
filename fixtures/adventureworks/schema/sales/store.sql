CREATE TABLE sales.store (
  businessentityid integer NOT NULL,
  name "Name" NOT NULL,
  salespersonid integer,
  demographics xml,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Store_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE sales.store ADD CONSTRAINT "FK_Store_BusinessEntity_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.businessentity (businessentityid);

ALTER TABLE sales.store ADD CONSTRAINT "FK_Store_SalesPerson_SalesPersonID"
  FOREIGN KEY (salespersonid) REFERENCES sales.salesperson (businessentityid);

COMMENT ON TABLE sales.store IS 'Customers (resellers) of Adventure Works products.';
COMMENT ON COLUMN sales.store.businessentityid IS 'Primary key. Foreign key to Customer.BusinessEntityID.';
COMMENT ON COLUMN sales.store.name IS 'Name of the store.';
COMMENT ON COLUMN sales.store.salespersonid IS 'ID of the sales person assigned to the customer. Foreign key to SalesPerson.BusinessEntityID.';
COMMENT ON COLUMN sales.store.demographics IS 'Demographic informationg about the store such as the number of employees, annual sales and store type.';
