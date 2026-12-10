CREATE TABLE production.productdescription (
  productdescriptionid serial NOT NULL,
  description varchar(400) NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductDescription_ProductDescriptionID" PRIMARY KEY (productdescriptionid)
);

COMMENT ON TABLE production.productdescription IS 'Product descriptions in several languages.';
COMMENT ON COLUMN production.productdescription.productdescriptionid IS 'Primary key for ProductDescription records.';
COMMENT ON COLUMN production.productdescription.description IS 'Description of the product.';
