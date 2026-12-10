CREATE TABLE production.product (
  productid serial NOT NULL,
  name "Name" NOT NULL,
  productnumber varchar(25) NOT NULL,
  makeflag "Flag" DEFAULT true NOT NULL,
  finishedgoodsflag "Flag" DEFAULT true NOT NULL,
  color varchar(15),
  safetystocklevel smallint NOT NULL,
  reorderpoint smallint NOT NULL,
  standardcost numeric NOT NULL,
  listprice numeric NOT NULL,
  size varchar(5),
  sizeunitmeasurecode char(3),
  weightunitmeasurecode char(3),
  weight numeric(8,2),
  daystomanufacture integer NOT NULL,
  productline char(2),
  class char(2),
  style char(2),
  productsubcategoryid integer,
  productmodelid integer,
  sellstartdate timestamp NOT NULL,
  sellenddate timestamp,
  discontinueddate timestamp,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_Product_SafetyStockLevel" CHECK (safetystocklevel > 0),
  CONSTRAINT "CK_Product_ReorderPoint" CHECK (reorderpoint > 0),
  CONSTRAINT "CK_Product_StandardCost" CHECK (standardcost >= 0.00),
  CONSTRAINT "CK_Product_ListPrice" CHECK (listprice >= 0.00),
  CONSTRAINT "CK_Product_Weight" CHECK (weight > 0.00),
  CONSTRAINT "CK_Product_DaysToManufacture" CHECK (daystomanufacture >= 0),
  CONSTRAINT "CK_Product_ProductLine" CHECK (upper(productline) IN ('S', 'T', 'M', 'R') OR productline IS NULL),
  CONSTRAINT "CK_Product_Class" CHECK (upper(class) IN ('L', 'M', 'H') OR class IS NULL),
  CONSTRAINT "CK_Product_Style" CHECK (upper(style) IN ('W', 'M', 'U') OR style IS NULL),
  CONSTRAINT "CK_Product_SellEndDate" CHECK (sellenddate >= sellstartdate OR sellenddate IS NULL),
  CONSTRAINT "PK_Product_ProductID" PRIMARY KEY (productid)
);

ALTER TABLE production.product ADD CONSTRAINT "FK_Product_UnitMeasure_SizeUnitMeasureCode"
  FOREIGN KEY (sizeunitmeasurecode) REFERENCES production.unitmeasure (unitmeasurecode);

ALTER TABLE production.product ADD CONSTRAINT "FK_Product_UnitMeasure_WeightUnitMeasureCode"
  FOREIGN KEY (weightunitmeasurecode) REFERENCES production.unitmeasure (unitmeasurecode);

ALTER TABLE production.product ADD CONSTRAINT "FK_Product_ProductModel_ProductModelID"
  FOREIGN KEY (productmodelid) REFERENCES production.productmodel (productmodelid);

ALTER TABLE production.product ADD CONSTRAINT "FK_Product_ProductSubcategory_ProductSubcategoryID"
  FOREIGN KEY (productsubcategoryid) REFERENCES production.productsubcategory (productsubcategoryid);

COMMENT ON TABLE production.product IS 'Products sold or used in the manfacturing of sold products.';
COMMENT ON COLUMN production.product.productid IS 'Primary key for Product records.';
COMMENT ON COLUMN production.product.name IS 'Name of the product.';
COMMENT ON COLUMN production.product.productnumber IS 'Unique product identification number.';
COMMENT ON COLUMN production.product.makeflag IS '0 = Product is purchased, 1 = Product is manufactured in-house.';
COMMENT ON COLUMN production.product.finishedgoodsflag IS '0 = Product is not a salable item. 1 = Product is salable.';
COMMENT ON COLUMN production.product.color IS 'Product color.';
COMMENT ON COLUMN production.product.safetystocklevel IS 'Minimum inventory quantity.';
COMMENT ON COLUMN production.product.reorderpoint IS 'Inventory level that triggers a purchase order or work order.';
COMMENT ON COLUMN production.product.standardcost IS 'Standard cost of the product.';
COMMENT ON COLUMN production.product.listprice IS 'Selling price.';
COMMENT ON COLUMN production.product.size IS 'Product size.';
COMMENT ON COLUMN production.product.sizeunitmeasurecode IS 'Unit of measure for Size column.';
COMMENT ON COLUMN production.product.weightunitmeasurecode IS 'Unit of measure for Weight column.';
COMMENT ON COLUMN production.product.weight IS 'Product weight.';
COMMENT ON COLUMN production.product.daystomanufacture IS 'Number of days required to manufacture the product.';
COMMENT ON COLUMN production.product.productline IS 'R = Road, M = Mountain, T = Touring, S = Standard';
COMMENT ON COLUMN production.product.class IS 'H = High, M = Medium, L = Low';
COMMENT ON COLUMN production.product.style IS 'W = Womens, M = Mens, U = Universal';
COMMENT ON COLUMN production.product.productsubcategoryid IS 'Product is a member of this product subcategory. Foreign key to ProductSubCategory.ProductSubCategoryID.';
COMMENT ON COLUMN production.product.productmodelid IS 'Product is a member of this product model. Foreign key to ProductModel.ProductModelID.';
COMMENT ON COLUMN production.product.sellstartdate IS 'Date the product was available for sale.';
COMMENT ON COLUMN production.product.sellenddate IS 'Date the product was no longer available for sale.';
COMMENT ON COLUMN production.product.discontinueddate IS 'Date the product was discontinued.';
