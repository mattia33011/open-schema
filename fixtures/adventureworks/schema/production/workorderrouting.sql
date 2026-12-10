CREATE TABLE production.workorderrouting (
  workorderid integer NOT NULL,
  productid integer NOT NULL,
  operationsequence smallint NOT NULL,
  locationid smallint NOT NULL,
  scheduledstartdate timestamp NOT NULL,
  scheduledenddate timestamp NOT NULL,
  actualstartdate timestamp,
  actualenddate timestamp,
  actualresourcehrs numeric(9,4),
  plannedcost numeric NOT NULL,
  actualcost numeric,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_WorkOrderRouting_ScheduledEndDate" CHECK (scheduledenddate >= scheduledstartdate),
  CONSTRAINT "CK_WorkOrderRouting_ActualEndDate" CHECK (actualenddate >= actualstartdate OR actualenddate IS NULL OR actualstartdate IS NULL),
  CONSTRAINT "CK_WorkOrderRouting_ActualResourceHrs" CHECK (actualresourcehrs >= 0.0000),
  CONSTRAINT "CK_WorkOrderRouting_PlannedCost" CHECK (plannedcost > 0.00),
  CONSTRAINT "CK_WorkOrderRouting_ActualCost" CHECK (actualcost > 0.00),
  CONSTRAINT "PK_WorkOrderRouting_WorkOrderID_ProductID_OperationSequence" PRIMARY KEY (workorderid, productid, operationsequence)
);

ALTER TABLE production.workorderrouting ADD CONSTRAINT "FK_WorkOrderRouting_Location_LocationID"
  FOREIGN KEY (locationid) REFERENCES production.location (locationid);

ALTER TABLE production.workorderrouting ADD CONSTRAINT "FK_WorkOrderRouting_WorkOrder_WorkOrderID"
  FOREIGN KEY (workorderid) REFERENCES production.workorder (workorderid);

COMMENT ON TABLE production.workorderrouting IS 'Work order details.';
COMMENT ON COLUMN production.workorderrouting.workorderid IS 'Primary key. Foreign key to WorkOrder.WorkOrderID.';
COMMENT ON COLUMN production.workorderrouting.productid IS 'Primary key. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.workorderrouting.operationsequence IS 'Primary key. Indicates the manufacturing process sequence.';
COMMENT ON COLUMN production.workorderrouting.locationid IS 'Manufacturing location where the part is processed. Foreign key to Location.LocationID.';
COMMENT ON COLUMN production.workorderrouting.scheduledstartdate IS 'Planned manufacturing start date.';
COMMENT ON COLUMN production.workorderrouting.scheduledenddate IS 'Planned manufacturing end date.';
COMMENT ON COLUMN production.workorderrouting.actualstartdate IS 'Actual start date.';
COMMENT ON COLUMN production.workorderrouting.actualenddate IS 'Actual end date.';
COMMENT ON COLUMN production.workorderrouting.actualresourcehrs IS 'Number of manufacturing hours used.';
COMMENT ON COLUMN production.workorderrouting.plannedcost IS 'Estimated manufacturing cost.';
COMMENT ON COLUMN production.workorderrouting.actualcost IS 'Actual manufacturing cost.';
