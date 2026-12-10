CREATE TABLE production.productreview (
  productreviewid serial NOT NULL,
  productid integer NOT NULL,
  reviewername "Name" NOT NULL,
  reviewdate timestamp DEFAULT now() NOT NULL,
  emailaddress varchar(50) NOT NULL,
  rating integer NOT NULL,
  comments varchar(3850),
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_ProductReview_Rating" CHECK (rating BETWEEN 1 AND 5),
  CONSTRAINT "PK_ProductReview_ProductReviewID" PRIMARY KEY (productreviewid)
);

ALTER TABLE production.productreview ADD CONSTRAINT "FK_ProductReview_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

COMMENT ON TABLE production.productreview IS 'Customer reviews of products they have purchased.';
COMMENT ON COLUMN production.productreview.productreviewid IS 'Primary key for ProductReview records.';
COMMENT ON COLUMN production.productreview.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.productreview.reviewername IS 'Name of the reviewer.';
COMMENT ON COLUMN production.productreview.reviewdate IS 'Date review was submitted.';
COMMENT ON COLUMN production.productreview.emailaddress IS 'Reviewer''s e-mail address.';
COMMENT ON COLUMN production.productreview.rating IS 'Product rating given by the reviewer. Scale is 1 to 5 with 5 as the highest rating.';
COMMENT ON COLUMN production.productreview.comments IS 'Reviewer''s comments';
