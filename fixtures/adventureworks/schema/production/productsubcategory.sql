CREATE TABLE production.productsubcategory (
  productsubcategoryid serial NOT NULL,
  productcategoryid integer NOT NULL,
  name "Name" NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductSubcategory_ProductSubcategoryID" PRIMARY KEY (productsubcategoryid)
);

ALTER TABLE production.productsubcategory ADD CONSTRAINT "FK_ProductSubcategory_ProductCategory_ProductCategoryID"
  FOREIGN KEY (productcategoryid) REFERENCES production.productcategory (productcategoryid);

COMMENT ON TABLE production.productsubcategory IS 'Product subcategories. See ProductCategory table.';
COMMENT ON COLUMN production.productsubcategory.productsubcategoryid IS 'Primary key for ProductSubcategory records.';
COMMENT ON COLUMN production.productsubcategory.productcategoryid IS 'Product category identification number. Foreign key to ProductCategory.ProductCategoryID.';
COMMENT ON COLUMN production.productsubcategory.name IS 'Subcategory description.';
