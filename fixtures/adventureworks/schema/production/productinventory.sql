CREATE TABLE production.productinventory (
  productid integer NOT NULL,
  locationid smallint NOT NULL,
  shelf varchar(10) NOT NULL,
  bin smallint NOT NULL,
  quantity smallint DEFAULT 0 NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ProductInventory_Bin" CHECK (bin BETWEEN 0 AND 100),
  CONSTRAINT "PK_ProductInventory_ProductID_LocationID" PRIMARY KEY (productid, locationid)
);

ALTER TABLE production.productinventory ADD CONSTRAINT "FK_ProductInventory_Location_LocationID"
  FOREIGN KEY (locationid) REFERENCES production.location (locationid);

ALTER TABLE production.productinventory ADD CONSTRAINT "FK_ProductInventory_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE production.productinventory IS 'Product inventory information.';
COMMENT ON COLUMN production.productinventory.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.productinventory.locationid IS 'Inventory location identification number. Foreign key to Location.LocationID.';
COMMENT ON COLUMN production.productinventory.shelf IS 'Storage compartment within an inventory location.';
COMMENT ON COLUMN production.productinventory.bin IS 'Storage container on a shelf in an inventory location.';
COMMENT ON COLUMN production.productinventory.quantity IS 'Quantity of products in the inventory location.';
