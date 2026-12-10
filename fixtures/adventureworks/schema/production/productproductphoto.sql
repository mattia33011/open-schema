CREATE TABLE production.productproductphoto (
  productid integer NOT NULL,
  productphotoid integer NOT NULL,
  "primary" "Flag" DEFAULT false NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductProductPhoto_ProductID_ProductPhotoID" PRIMARY KEY (productid, productphotoid)
);

ALTER TABLE production.productproductphoto ADD CONSTRAINT "FK_ProductProductPhoto_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE production.productproductphoto ADD CONSTRAINT "FK_ProductProductPhoto_ProductPhoto_ProductPhotoID"
  FOREIGN KEY (productphotoid) REFERENCES production.productphoto (productphotoid);

COMMENT ON TABLE production.productproductphoto IS 'Cross-reference table mapping products and product photos.';
COMMENT ON COLUMN production.productproductphoto.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.productproductphoto.productphotoid IS 'Product photo identification number. Foreign key to ProductPhoto.ProductPhotoID.';
COMMENT ON COLUMN production.productproductphoto."primary" IS '0 = Photo is not the principal image. 1 = Photo is the principal image.';
