CREATE TABLE sales.salesterritoryhistory (
  businessentityid integer NOT NULL,
  territoryid integer NOT NULL,
  startdate timestamp NOT NULL,
  enddate timestamp,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesTerritoryHistory_EndDate" CHECK (enddate >= startdate OR enddate IS NULL),
  CONSTRAINT "PK_SalesTerritoryHistory_BusinessEntityID_StartDate_TerritoryID" PRIMARY KEY (businessentityid, startdate, territoryid)
);

ALTER TABLE sales.salesterritoryhistory ADD CONSTRAINT "FK_SalesTerritoryHistory_SalesPerson_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES sales.salesperson (businessentityid);

ALTER TABLE sales.salesterritoryhistory ADD CONSTRAINT "FK_SalesTerritoryHistory_SalesTerritory_TerritoryID"
  FOREIGN KEY (territoryid) REFERENCES sales.salesterritory (territoryid);

COMMENT ON TABLE sales.salesterritoryhistory IS 'Sales representative transfers to other sales territories.';
COMMENT ON COLUMN sales.salesterritoryhistory.businessentityid IS 'Primary key. The sales rep.  Foreign key to SalesPerson.BusinessEntityID.';
COMMENT ON COLUMN sales.salesterritoryhistory.territoryid IS 'Primary key. Territory identification number. Foreign key to SalesTerritory.SalesTerritoryID.';
COMMENT ON COLUMN sales.salesterritoryhistory.startdate IS 'Primary key. Date the sales representive started work in the territory.';
COMMENT ON COLUMN sales.salesterritoryhistory.enddate IS 'Date the sales representative left work in the territory.';
