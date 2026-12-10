CREATE TABLE humanresources.employeepayhistory (
  businessentityid integer NOT NULL,
  ratechangedate timestamp NOT NULL,
  rate numeric NOT NULL,
  payfrequency smallint NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_EmployeePayHistory_PayFrequency" CHECK (payfrequency IN (1, 2)),
  CONSTRAINT "CK_EmployeePayHistory_Rate" CHECK (rate BETWEEN 6.50 AND 200.00),
  CONSTRAINT "PK_EmployeePayHistory_BusinessEntityID_RateChangeDate" PRIMARY KEY (businessentityid, ratechangedate)
);

ALTER TABLE humanresources.employeepayhistory ADD CONSTRAINT "FK_EmployeePayHistory_Employee_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES humanresources.employee (businessentityid);

COMMENT ON TABLE humanresources.employeepayhistory IS 'Employee pay history.';
COMMENT ON COLUMN humanresources.employeepayhistory.businessentityid IS 'Employee identification number. Foreign key to Employee.BusinessEntityID.';
COMMENT ON COLUMN humanresources.employeepayhistory.ratechangedate IS 'Date the change in pay is effective';
COMMENT ON COLUMN humanresources.employeepayhistory.rate IS 'Salary hourly rate.';
COMMENT ON COLUMN humanresources.employeepayhistory.payfrequency IS '1 = Salary received monthly, 2 = Salary received biweekly';
