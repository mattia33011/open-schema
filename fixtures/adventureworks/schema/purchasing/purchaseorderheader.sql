CREATE TABLE purchasing.purchaseorderheader (
  purchaseorderid serial NOT NULL,
  revisionnumber smallint DEFAULT 0 NOT NULL,
  status smallint DEFAULT 1 NOT NULL,
  employeeid integer NOT NULL,
  vendorid integer NOT NULL,
  shipmethodid integer NOT NULL,
  orderdate timestamp DEFAULT now() NOT NULL,
  shipdate timestamp,
  subtotal numeric DEFAULT 0.00 NOT NULL,
  taxamt numeric DEFAULT 0.00 NOT NULL,
  freight numeric DEFAULT 0.00 NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_PurchaseOrderHeader_Status" CHECK (status BETWEEN 1 AND 4),
  CONSTRAINT "CK_PurchaseOrderHeader_ShipDate" CHECK (shipdate >= orderdate OR shipdate IS NULL),
  CONSTRAINT "CK_PurchaseOrderHeader_SubTotal" CHECK (subtotal >= 0.00),
  CONSTRAINT "CK_PurchaseOrderHeader_TaxAmt" CHECK (taxamt >= 0.00),
  CONSTRAINT "CK_PurchaseOrderHeader_Freight" CHECK (freight >= 0.00),
  CONSTRAINT "PK_PurchaseOrderHeader_PurchaseOrderID" PRIMARY KEY (purchaseorderid)
);

ALTER TABLE purchasing.purchaseorderheader ADD CONSTRAINT "FK_PurchaseOrderHeader_Employee_EmployeeID"
  FOREIGN KEY (employeeid) REFERENCES humanresources.employee (businessentityid);

ALTER TABLE purchasing.purchaseorderheader ADD CONSTRAINT "FK_PurchaseOrderHeader_Vendor_VendorID"
  FOREIGN KEY (vendorid) REFERENCES purchasing.vendor (businessentityid);

ALTER TABLE purchasing.purchaseorderheader ADD CONSTRAINT "FK_PurchaseOrderHeader_ShipMethod_ShipMethodID"
  FOREIGN KEY (shipmethodid) REFERENCES purchasing.shipmethod (shipmethodid);

COMMENT ON TABLE purchasing.purchaseorderheader IS 'General purchase order information. See PurchaseOrderDetail.';
COMMENT ON COLUMN purchasing.purchaseorderheader.purchaseorderid IS 'Primary key.';
COMMENT ON COLUMN purchasing.purchaseorderheader.revisionnumber IS 'Incremental number to track changes to the purchase order over time.';
COMMENT ON COLUMN purchasing.purchaseorderheader.status IS 'Order current status. 1 = Pending; 2 = Approved; 3 = Rejected; 4 = Complete';
COMMENT ON COLUMN purchasing.purchaseorderheader.employeeid IS 'Employee who created the purchase order. Foreign key to Employee.BusinessEntityID.';
COMMENT ON COLUMN purchasing.purchaseorderheader.vendorid IS 'Vendor with whom the purchase order is placed. Foreign key to Vendor.BusinessEntityID.';
COMMENT ON COLUMN purchasing.purchaseorderheader.shipmethodid IS 'Shipping method. Foreign key to ShipMethod.ShipMethodID.';
COMMENT ON COLUMN purchasing.purchaseorderheader.orderdate IS 'Purchase order creation date.';
COMMENT ON COLUMN purchasing.purchaseorderheader.shipdate IS 'Estimated shipment date from the vendor.';
COMMENT ON COLUMN purchasing.purchaseorderheader.subtotal IS 'Purchase order subtotal. Computed as SUM(PurchaseOrderDetail.LineTotal)for the appropriate PurchaseOrderID.';
COMMENT ON COLUMN purchasing.purchaseorderheader.taxamt IS 'Tax amount.';
COMMENT ON COLUMN purchasing.purchaseorderheader.freight IS 'Shipping cost.';
