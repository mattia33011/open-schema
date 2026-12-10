CREATE TABLE sales.salesperson (
  businessentityid integer NOT NULL,
  territoryid integer,
  salesquota numeric,
  bonus numeric DEFAULT 0.00 NOT NULL,
  commissionpct numeric DEFAULT 0.00 NOT NULL,
  salesytd numeric DEFAULT 0.00 NOT NULL,
  saleslastyear numeric DEFAULT 0.00 NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesPerson_SalesQuota" CHECK (salesquota > 0.00),
  CONSTRAINT "CK_SalesPerson_Bonus" CHECK (bonus >= 0.00),
  CONSTRAINT "CK_SalesPerson_CommissionPct" CHECK (commissionpct >= 0.00),
  CONSTRAINT "CK_SalesPerson_SalesYTD" CHECK (salesytd >= 0.00),
  CONSTRAINT "CK_SalesPerson_SalesLastYear" CHECK (saleslastyear >= 0.00),
  CONSTRAINT "PK_SalesPerson_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE sales.salesperson ADD CONSTRAINT "FK_SalesPerson_Employee_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES humanresources.employee (businessentityid);

ALTER TABLE sales.salesperson ADD CONSTRAINT "FK_SalesPerson_SalesTerritory_TerritoryID"
  FOREIGN KEY (territoryid) REFERENCES sales.salesterritory (territoryid);

COMMENT ON TABLE sales.salesperson IS 'Sales representative current information.';
COMMENT ON COLUMN sales.salesperson.businessentityid IS 'Primary key for SalesPerson records. Foreign key to Employee.BusinessEntityID';
COMMENT ON COLUMN sales.salesperson.territoryid IS 'Territory currently assigned to. Foreign key to SalesTerritory.SalesTerritoryID.';
COMMENT ON COLUMN sales.salesperson.salesquota IS 'Projected yearly sales.';
COMMENT ON COLUMN sales.salesperson.bonus IS 'Bonus due if quota is met.';
COMMENT ON COLUMN sales.salesperson.commissionpct IS 'Commision percent received per sale.';
COMMENT ON COLUMN sales.salesperson.salesytd IS 'Sales total year to date.';
COMMENT ON COLUMN sales.salesperson.saleslastyear IS 'Sales total of previous year.';
