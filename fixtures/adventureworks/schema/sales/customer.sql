CREATE TABLE sales.customer (
  customerid serial NOT NULL,
  personid integer,
  storeid integer,
  territoryid integer,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Customer_CustomerID" PRIMARY KEY (customerid)
);

ALTER TABLE sales.customer ADD CONSTRAINT "FK_Customer_Person_PersonID"
  FOREIGN KEY (personid) REFERENCES person.person (businessentityid);

ALTER TABLE sales.customer ADD CONSTRAINT "FK_Customer_Store_StoreID"
  FOREIGN KEY (storeid) REFERENCES sales.store (businessentityid);

ALTER TABLE sales.customer ADD CONSTRAINT "FK_Customer_SalesTerritory_TerritoryID"
  FOREIGN KEY (territoryid) REFERENCES sales.salesterritory (territoryid);

COMMENT ON TABLE sales.customer IS 'Current customer information. Also see the Person and Store tables.';
COMMENT ON COLUMN sales.customer.customerid IS 'Primary key.';
COMMENT ON COLUMN sales.customer.personid IS 'Foreign key to Person.BusinessEntityID';
COMMENT ON COLUMN sales.customer.storeid IS 'Foreign key to Store.BusinessEntityID';
COMMENT ON COLUMN sales.customer.territoryid IS 'ID of the territory in which the customer is located. Foreign key to SalesTerritory.SalesTerritoryID.';
