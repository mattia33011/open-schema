CREATE TABLE sales.specialofferproduct (
  specialofferid integer NOT NULL,
  productid integer NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_SpecialOfferProduct_SpecialOfferID_ProductID" PRIMARY KEY (specialofferid, productid)
);

ALTER TABLE sales.specialofferproduct ADD CONSTRAINT "FK_SpecialOfferProduct_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE sales.specialofferproduct ADD CONSTRAINT "FK_SpecialOfferProduct_SpecialOffer_SpecialOfferID"
  FOREIGN KEY (specialofferid) REFERENCES sales.specialoffer (specialofferid);

COMMENT ON TABLE sales.specialofferproduct IS 'Cross-reference table mapping products to special offer discounts.';
COMMENT ON COLUMN sales.specialofferproduct.specialofferid IS 'Primary key for SpecialOfferProduct records.';
COMMENT ON COLUMN sales.specialofferproduct.productid IS 'Product identification number. Foreign key to Product.ProductID.';
