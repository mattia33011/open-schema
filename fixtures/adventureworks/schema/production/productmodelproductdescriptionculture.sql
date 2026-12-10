CREATE TABLE production.productmodelproductdescriptionculture (
  productmodelid integer NOT NULL,
  productdescriptionid integer NOT NULL,
  cultureid char(6) NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductModelProductDescriptionCulture_ProductModelID_Product" PRIMARY KEY (productmodelid, productdescriptionid, cultureid)
);

ALTER TABLE production.productmodelproductdescriptionculture ADD CONSTRAINT "FK_ProductModelProductDescriptionCulture_ProductDescription_Pro"
  FOREIGN KEY (productdescriptionid) REFERENCES production.productdescription (productdescriptionid);

ALTER TABLE production.productmodelproductdescriptionculture ADD CONSTRAINT "FK_ProductModelProductDescriptionCulture_Culture_CultureID"
  FOREIGN KEY (cultureid) REFERENCES production.culture (cultureid);

ALTER TABLE production.productmodelproductdescriptionculture ADD CONSTRAINT "FK_ProductModelProductDescriptionCulture_ProductModel_ProductMo"
  FOREIGN KEY (productmodelid) REFERENCES production.productmodel (productmodelid);

COMMENT ON TABLE production.productmodelproductdescriptionculture IS 'Cross-reference table mapping product descriptions and the language the description is written in.';
COMMENT ON COLUMN production.productmodelproductdescriptionculture.productmodelid IS 'Primary key. Foreign key to ProductModel.ProductModelID.';
COMMENT ON COLUMN production.productmodelproductdescriptionculture.productdescriptionid IS 'Primary key. Foreign key to ProductDescription.ProductDescriptionID.';
COMMENT ON COLUMN production.productmodelproductdescriptionculture.cultureid IS 'Culture identification number. Foreign key to Culture.CultureID.';
