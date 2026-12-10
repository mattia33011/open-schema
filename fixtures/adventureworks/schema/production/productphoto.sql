CREATE TABLE production.productphoto (
  productphotoid serial NOT NULL,
  thumbnailphoto bytea,
  thumbnailphotofilename varchar(50),
  largephoto bytea,
  largephotofilename varchar(50),
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductPhoto_ProductPhotoID" PRIMARY KEY (productphotoid)
);

COMMENT ON TABLE production.productphoto IS 'Product images.';
COMMENT ON COLUMN production.productphoto.productphotoid IS 'Primary key for ProductPhoto records.';
COMMENT ON COLUMN production.productphoto.thumbnailphoto IS 'Small image of the product.';
COMMENT ON COLUMN production.productphoto.thumbnailphotofilename IS 'Small image file name.';
COMMENT ON COLUMN production.productphoto.largephoto IS 'Large image of the product.';
COMMENT ON COLUMN production.productphoto.largephotofilename IS 'Large image file name.';
