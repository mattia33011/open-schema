CREATE TABLE production.transactionhistory (
  transactionid serial NOT NULL,
  productid integer NOT NULL,
  referenceorderid integer NOT NULL,
  referenceorderlineid integer DEFAULT 0 NOT NULL,
  transactiondate timestamp DEFAULT now() NOT NULL,
  transactiontype char(1) NOT NULL,
  quantity integer NOT NULL,
  actualcost numeric NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_TransactionHistory_TransactionType" CHECK (upper(transactiontype) IN ('W', 'S', 'P')),
  CONSTRAINT "PK_TransactionHistory_TransactionID" PRIMARY KEY (transactionid)
);

ALTER TABLE production.transactionhistory ADD CONSTRAINT "FK_TransactionHistory_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE production.transactionhistory IS 'Record of each purchase order, sales order, or work order transaction year to date.';
COMMENT ON COLUMN production.transactionhistory.transactionid IS 'Primary key for TransactionHistory records.';
COMMENT ON COLUMN production.transactionhistory.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.transactionhistory.referenceorderid IS 'Purchase order, sales order, or work order identification number.';
COMMENT ON COLUMN production.transactionhistory.referenceorderlineid IS 'Line number associated with the purchase order, sales order, or work order.';
COMMENT ON COLUMN production.transactionhistory.transactiondate IS 'Date and time of the transaction.';
COMMENT ON COLUMN production.transactionhistory.transactiontype IS 'W = WorkOrder, S = SalesOrder, P = PurchaseOrder';
COMMENT ON COLUMN production.transactionhistory.quantity IS 'Product quantity.';
COMMENT ON COLUMN production.transactionhistory.actualcost IS 'Product cost.';
