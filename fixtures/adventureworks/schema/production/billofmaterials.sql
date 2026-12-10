CREATE TABLE production.billofmaterials (
  billofmaterialsid serial NOT NULL,
  productassemblyid integer,
  componentid integer NOT NULL,
  startdate timestamp DEFAULT now() NOT NULL,
  enddate timestamp,
  unitmeasurecode char(3) NOT NULL,
  bomlevel smallint NOT NULL,
  perassemblyqty numeric(8,2) DEFAULT 1.00 NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_BillOfMaterials_EndDate" CHECK (enddate > startdate OR enddate IS NULL),
  CONSTRAINT "CK_BillOfMaterials_ProductAssemblyID" CHECK (productassemblyid <> componentid),
  CONSTRAINT "CK_BillOfMaterials_BOMLevel" CHECK ((productassemblyid IS NULL AND bomlevel = 0 AND perassemblyqty = 1.00) OR (productassemblyid IS NOT NULL AND bomlevel >= 1)),
  CONSTRAINT "CK_BillOfMaterials_PerAssemblyQty" CHECK (perassemblyqty >= 1.00),
  CONSTRAINT "PK_BillOfMaterials_BillOfMaterialsID" PRIMARY KEY (billofmaterialsid)
);

ALTER TABLE production.billofmaterials ADD CONSTRAINT "FK_BillOfMaterials_Product_ProductAssemblyID"
  FOREIGN KEY (productassemblyid) REFERENCES production.product (productid);

ALTER TABLE production.billofmaterials ADD CONSTRAINT "FK_BillOfMaterials_Product_ComponentID"
  FOREIGN KEY (componentid) REFERENCES production.product (productid);

ALTER TABLE production.billofmaterials ADD CONSTRAINT "FK_BillOfMaterials_UnitMeasure_UnitMeasureCode"
  FOREIGN KEY (unitmeasurecode) REFERENCES production.unitmeasure (unitmeasurecode);

COMMENT ON TABLE production.billofmaterials IS 'Items required to make bicycles and bicycle subassemblies. It identifies the heirarchical relationship between a parent product and its components.';
COMMENT ON COLUMN production.billofmaterials.billofmaterialsid IS 'Primary key for BillOfMaterials records.';
COMMENT ON COLUMN production.billofmaterials.productassemblyid IS 'Parent product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.billofmaterials.componentid IS 'Component identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.billofmaterials.startdate IS 'Date the component started being used in the assembly item.';
COMMENT ON COLUMN production.billofmaterials.enddate IS 'Date the component stopped being used in the assembly item.';
COMMENT ON COLUMN production.billofmaterials.unitmeasurecode IS 'Standard code identifying the unit of measure for the quantity.';
COMMENT ON COLUMN production.billofmaterials.bomlevel IS 'Indicates the depth the component is from its parent (AssemblyID).';
COMMENT ON COLUMN production.billofmaterials.perassemblyqty IS 'Quantity of the component needed to create the assembly.';
