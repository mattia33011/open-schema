CREATE TABLE sales.specialoffer (
  specialofferid serial NOT NULL,
  description varchar(255) NOT NULL,
  discountpct numeric DEFAULT 0.00 NOT NULL,
  type varchar(50) NOT NULL,
  category varchar(50) NOT NULL,
  startdate timestamp NOT NULL,
  enddate timestamp NOT NULL,
  minqty integer DEFAULT 0 NOT NULL,
  maxqty integer,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SpecialOffer_EndDate" CHECK (enddate >= startdate),
  CONSTRAINT "CK_SpecialOffer_DiscountPct" CHECK (discountpct >= 0.00),
  CONSTRAINT "CK_SpecialOffer_MinQty" CHECK (minqty >= 0),
  CONSTRAINT "CK_SpecialOffer_MaxQty" CHECK (maxqty >= 0),
  CONSTRAINT "PK_SpecialOffer_SpecialOfferID" PRIMARY KEY (specialofferid)
);

COMMENT ON TABLE sales.specialoffer IS 'Sale discounts lookup table.';
COMMENT ON COLUMN sales.specialoffer.specialofferid IS 'Primary key for SpecialOffer records.';
COMMENT ON COLUMN sales.specialoffer.description IS 'Discount description.';
COMMENT ON COLUMN sales.specialoffer.discountpct IS 'Discount precentage.';
COMMENT ON COLUMN sales.specialoffer.type IS 'Discount type category.';
COMMENT ON COLUMN sales.specialoffer.category IS 'Group the discount applies to such as Reseller or Customer.';
COMMENT ON COLUMN sales.specialoffer.startdate IS 'Discount start date.';
COMMENT ON COLUMN sales.specialoffer.enddate IS 'Discount end date.';
COMMENT ON COLUMN sales.specialoffer.minqty IS 'Minimum discount percent allowed.';
COMMENT ON COLUMN sales.specialoffer.maxqty IS 'Maximum discount percent allowed.';
