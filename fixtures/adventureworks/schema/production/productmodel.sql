CREATE TABLE production.productmodel (
  productmodelid serial NOT NULL,
  name "Name" NOT NULL,
  catalogdescription xml,
  instructions xml,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductModel_ProductModelID" PRIMARY KEY (productmodelid)
);

COMMENT ON TABLE production.productmodel IS 'Product model classification.';
COMMENT ON COLUMN production.productmodel.productmodelid IS 'Primary key for ProductModel records.';
COMMENT ON COLUMN production.productmodel.name IS 'Product model description.';
COMMENT ON COLUMN production.productmodel.catalogdescription IS 'Detailed product catalog information in xml format.';
COMMENT ON COLUMN production.productmodel.instructions IS 'Manufacturing instructions in xml format.';
