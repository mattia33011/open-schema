CREATE TABLE production.productmodelillustration (
  productmodelid integer NOT NULL,
  illustrationid integer NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_ProductModelIllustration_ProductModelID_IllustrationID" PRIMARY KEY (productmodelid, illustrationid)
);

ALTER TABLE production.productmodelillustration ADD CONSTRAINT "FK_ProductModelIllustration_ProductModel_ProductModelID"
  FOREIGN KEY (productmodelid) REFERENCES production.productmodel (productmodelid);

ALTER TABLE production.productmodelillustration ADD CONSTRAINT "FK_ProductModelIllustration_Illustration_IllustrationID"
  FOREIGN KEY (illustrationid) REFERENCES production.illustration (illustrationid);

COMMENT ON TABLE production.productmodelillustration IS 'Cross-reference table mapping product models and illustrations.';
COMMENT ON COLUMN production.productmodelillustration.productmodelid IS 'Primary key. Foreign key to ProductModel.ProductModelID.';
COMMENT ON COLUMN production.productmodelillustration.illustrationid IS 'Primary key. Foreign key to Illustration.IllustrationID.';
