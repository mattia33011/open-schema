CREATE TABLE production.productdocument (
  productid integer NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  documentnode varchar DEFAULT '/',
  CONSTRAINT "PK_ProductDocument_ProductID_DocumentNode" PRIMARY KEY (productid, documentnode)
);

ALTER TABLE production.productdocument ADD CONSTRAINT "FK_ProductDocument_Product_ProductID"
  FOREIGN KEY (productid) REFERENCES production.product (productid);

ALTER TABLE production.productdocument ADD CONSTRAINT "FK_ProductDocument_Document_DocumentNode"
  FOREIGN KEY (documentnode) REFERENCES production.document (documentnode);

COMMENT ON TABLE production.productdocument IS 'Cross-reference table mapping products to related product documents.';
COMMENT ON COLUMN production.productdocument.productid IS 'Product identification number. Foreign key to Product.ProductID.';
COMMENT ON COLUMN production.productdocument.documentnode IS 'Document identification number. Foreign key to Document.DocumentNode.';
