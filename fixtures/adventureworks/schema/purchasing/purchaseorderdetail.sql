CREATE TABLE purchasing.purchaseorderdetail (
  purchaseorderid integer NOT NULL,
  purchaseorderdetailid serial NOT NULL,
  duedate timestamp NOT NULL,
  orderqty smallint NOT NULL,
  productid integer NOT NULL,
  unitprice numeric NOT NULL,
  receivedqty numeric(8,2) NOT NULL,
  rejectedqty numeric(8,2) NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_PurchaseOrderDetail_OrderQty" CHECK (orderqty > 0),
  CONSTRAINT "CK_PurchaseOrderDetail_UnitPrice" CHECK (unitprice >= 0.00),
  CONSTRAINT "CK_PurchaseOrderDetail_ReceivedQty" CHECK (receivedqty >= 0.00),
  CONSTRAINT "CK_PurchaseOrderDetail_RejectedQty" CHECK (rejectedqty >= 0.00),
  CONSTRAINT "PK_PurchaseOrderDetail_PurchaseOrderID_PurchaseOrderDetailID" PRIMARY KEY (purchaseorderid, purchaseorderdetailid)
);

ALTER TABLE purchasing.purchaseorderdetail ADD CONSTRAINT "FK_PurchaseOrderDetail_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE purchasing.purchaseorderdetail ADD CONSTRAINT "FK_PurchaseOrderDetail_PurchaseOrderHeader_PurchaseOrderID"
  FOREIGN KEY (purchaseorderid) REFERENCES purchasing.purchaseorderheader (purchaseorderid);

COMMENT ON TABLE purchasing.purchaseorderdetail IS 'Individual products associated with a specific purchase order. See PurchaseOrderHeader.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.purchaseorderid IS 'Primary key. Foreign key to PurchaseOrderHeader.PurchaseOrderID.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.purchaseorderdetailid IS 'Primary key. One line number per purchased product.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.duedate IS 'Date the product is expected to be received.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.orderqty IS 'Quantity ordered.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.unitprice IS 'Vendor''s selling price of a single product.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.receivedqty IS 'Quantity actually received from the vendor.';
COMMENT ON COLUMN purchasing.purchaseorderdetail.rejectedqty IS 'Quantity rejected during inspection.';
