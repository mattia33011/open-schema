CREATE TABLE production.transactionhistoryarchive (
  transactionid integer NOT NULL,
  productid integer NOT NULL,
  referenceorderid integer NOT NULL,
  referenceorderlineid integer DEFAULT 0 NOT NULL,
  transactiondate timestamp DEFAULT now() NOT NULL,
  transactiontype char(1) NOT NULL,
  quantity integer NOT NULL,
  actualcost numeric NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_TransactionHistoryArchive_TransactionType" CHECK (upper(transactiontype) IN ('W', 'S', 'P')),
  CONSTRAINT "PK_TransactionHistoryArchive_TransactionID" PRIMARY KEY (transactionid)
);

COMMENT ON TABLE production.transactionhistoryarchive IS 'Transactions for previous years.';
COMMENT ON COLUMN production.transactionhistoryarchive.transactionid IS 'Primary key for TransactionHistoryArchive records.';
COMMENT ON COLUMN production.transactionhistoryarchive.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.transactionhistoryarchive.referenceorderid IS 'Purchase order, sales order, or work order identification number.';
COMMENT ON COLUMN production.transactionhistoryarchive.referenceorderlineid IS 'Line number associated with the purchase order, sales order, or work order.';
COMMENT ON COLUMN production.transactionhistoryarchive.transactiondate IS 'Date and time of the transaction.';
COMMENT ON COLUMN production.transactionhistoryarchive.transactiontype IS 'W = Work Order, S = Sales Order, P = Purchase Order';
COMMENT ON COLUMN production.transactionhistoryarchive.quantity IS 'Product quantity.';
COMMENT ON COLUMN production.transactionhistoryarchive.actualcost IS 'Product cost.';
