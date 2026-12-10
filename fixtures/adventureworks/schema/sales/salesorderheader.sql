CREATE TABLE sales.salesorderheader (
  salesorderid serial NOT NULL,
  revisionnumber smallint DEFAULT 0 NOT NULL,
  orderdate timestamp DEFAULT now() NOT NULL,
  duedate timestamp NOT NULL,
  shipdate timestamp,
  status smallint DEFAULT 1 NOT NULL,
  onlineorderflag "Flag" DEFAULT true NOT NULL,
  purchaseordernumber "OrderNumber",
  accountnumber "AccountNumber",
  customerid integer NOT NULL,
  salespersonid integer,
  territoryid integer,
  billtoaddressid integer NOT NULL,
  shiptoaddressid integer NOT NULL,
  shipmethodid integer NOT NULL,
  creditcardid integer,
  creditcardapprovalcode varchar(15),
  currencyrateid integer,
  subtotal numeric DEFAULT 0.00 NOT NULL,
  taxamt numeric DEFAULT 0.00 NOT NULL,
  freight numeric DEFAULT 0.00 NOT NULL,
  totaldue numeric,
  comment varchar(128),
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_SalesOrderHeader_Status" CHECK (status BETWEEN 0 AND 8),
  CONSTRAINT "CK_SalesOrderHeader_DueDate" CHECK (duedate >= orderdate),
  CONSTRAINT "CK_SalesOrderHeader_ShipDate" CHECK (shipdate >= orderdate OR shipdate IS NULL),
  CONSTRAINT "CK_SalesOrderHeader_SubTotal" CHECK (subtotal >= 0.00),
  CONSTRAINT "CK_SalesOrderHeader_TaxAmt" CHECK (taxamt >= 0.00),
  CONSTRAINT "CK_SalesOrderHeader_Freight" CHECK (freight >= 0.00),
  CONSTRAINT "PK_SalesOrderHeader_SalesOrderID" PRIMARY KEY (salesorderid)
);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_Address_BillToAddressID"
  FOREIGN KEY (billtoaddressid) REFERENCES person.address (addressid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_Address_ShipToAddressID"
  FOREIGN KEY (shiptoaddressid) REFERENCES person.address (addressid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_CreditCard_CreditCardID"
  FOREIGN KEY (creditcardid) REFERENCES sales.creditcard (creditcardid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_CurrencyRate_CurrencyRateID"
  FOREIGN KEY (currencyrateid) REFERENCES sales.currencyrate (currencyrateid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_Customer_CustomerID"
  FOREIGN KEY (customerid) REFERENCES sales.customer (customerid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_SalesPerson_SalesPersonID"
  FOREIGN KEY (salespersonid) REFERENCES sales.salesperson (businessentityid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_ShipMethod_ShipMethodID"
  FOREIGN KEY (shipmethodid) REFERENCES purchasing.shipmethod (shipmethodid);

ALTER TABLE sales.salesorderheader ADD CONSTRAINT "FK_SalesOrderHeader_SalesTerritory_TerritoryID"
  FOREIGN KEY (territoryid) REFERENCES sales.salesterritory (territoryid);

COMMENT ON TABLE sales.salesorderheader IS 'General sales order information.';
COMMENT ON COLUMN sales.salesorderheader.salesorderid IS 'Primary key.';
COMMENT ON COLUMN sales.salesorderheader.revisionnumber IS 'Incremental number to track changes to the sales order over time.';
COMMENT ON COLUMN sales.salesorderheader.orderdate IS 'Dates the sales order was created.';
COMMENT ON COLUMN sales.salesorderheader.duedate IS 'Date the order is due to the customer.';
COMMENT ON COLUMN sales.salesorderheader.shipdate IS 'Date the order was shipped to the customer.';
COMMENT ON COLUMN sales.salesorderheader.status IS 'Order current status. 1 = In process; 2 = Approved; 3 = Backordered; 4 = Rejected; 5 = Shipped; 6 = Cancelled';
COMMENT ON COLUMN sales.salesorderheader.onlineorderflag IS '0 = Order placed by sales person. 1 = Order placed online by customer.';
COMMENT ON COLUMN sales.salesorderheader.purchaseordernumber IS 'Customer purchase order number reference.';
COMMENT ON COLUMN sales.salesorderheader.accountnumber IS 'Financial accounting number reference.';
COMMENT ON COLUMN sales.salesorderheader.customerid IS 'Customer identification number. Foreign key to Customer.BusinessEntityID.';
COMMENT ON COLUMN sales.salesorderheader.salespersonid IS 'Sales person who created the sales order. Foreign key to SalesPerson.BusinessEntityID.';
COMMENT ON COLUMN sales.salesorderheader.territoryid IS 'Territory in which the sale was made. Foreign key to SalesTerritory.SalesTerritoryID.';
COMMENT ON COLUMN sales.salesorderheader.billtoaddressid IS 'Customer billing address. Foreign key to Address.AddressID.';
COMMENT ON COLUMN sales.salesorderheader.shiptoaddressid IS 'Customer shipping address. Foreign key to Address.AddressID.';
COMMENT ON COLUMN sales.salesorderheader.shipmethodid IS 'Shipping method. Foreign key to ShipMethod.ShipMethodID.';
COMMENT ON COLUMN sales.salesorderheader.creditcardid IS 'Credit card identification number. Foreign key to CreditCard.CreditCardID.';
COMMENT ON COLUMN sales.salesorderheader.creditcardapprovalcode IS 'Approval code provided by the credit card company.';
COMMENT ON COLUMN sales.salesorderheader.currencyrateid IS 'Currency exchange rate used. Foreign key to CurrencyRate.CurrencyRateID.';
COMMENT ON COLUMN sales.salesorderheader.subtotal IS 'Sales subtotal. Computed as SUM(SalesOrderDetail.LineTotal)for the appropriate SalesOrderID.';
COMMENT ON COLUMN sales.salesorderheader.taxamt IS 'Tax amount.';
COMMENT ON COLUMN sales.salesorderheader.freight IS 'Shipping cost.';
COMMENT ON COLUMN sales.salesorderheader.totaldue IS 'Total due from customer. Computed as Subtotal + TaxAmt + Freight.';
COMMENT ON COLUMN sales.salesorderheader.comment IS 'Sales representative comments.';
