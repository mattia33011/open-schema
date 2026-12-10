CREATE TABLE production.productcategory (
  productcategoryid serial NOT NULL,
  name "Name" NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductCategory_ProductCategoryID" PRIMARY KEY (productcategoryid)
);

COMMENT ON TABLE production.productcategory IS 'High-level product categorization.';
COMMENT ON COLUMN production.productcategory.productcategoryid IS 'Primary key for ProductCategory records.';
COMMENT ON COLUMN production.productcategory.name IS 'Category description.';
