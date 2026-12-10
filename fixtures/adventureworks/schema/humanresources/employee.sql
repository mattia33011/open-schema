CREATE TABLE humanresources.employee (
  businessentityid integer NOT NULL,
  nationalidnumber varchar(15) NOT NULL,
  loginid varchar(256) NOT NULL,
  jobtitle varchar(50) NOT NULL,
  birthdate date NOT NULL,
  maritalstatus char(1) NOT NULL,
  gender char(1) NOT NULL,
  hiredate date NOT NULL,
  salariedflag "Flag" DEFAULT true NOT NULL,
  vacationhours smallint DEFAULT 0 NOT NULL,
  sickleavehours smallint DEFAULT 0 NOT NULL,
  currentflag "Flag" DEFAULT true NOT NULL,
  rowguid uuid DEFAULT uuid_generate_v1() NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  organizationnode varchar DEFAULT '/',
  CONSTRAINT "CK_Employee_BirthDate" CHECK (birthdate BETWEEN '1930-01-01' AND now() - '18 years'::interval),
  CONSTRAINT "CK_Employee_MaritalStatus" CHECK (upper(maritalstatus) IN ('M', 'S')),
  CONSTRAINT "CK_Employee_HireDate" CHECK (hiredate BETWEEN '1996-07-01' AND now() + '1 day'::interval),
  CONSTRAINT "CK_Employee_Gender" CHECK (upper(gender) IN ('M', 'F')),
  CONSTRAINT "CK_Employee_VacationHours" CHECK (vacationhours BETWEEN -40 AND 240),
  CONSTRAINT "CK_Employee_SickLeaveHours" CHECK (sickleavehours BETWEEN 0 AND 120),
  CONSTRAINT "PK_Employee_BusinessEntityID" PRIMARY KEY (businessentityid)
);

ALTER TABLE humanresources.employee ADD CONSTRAINT "FK_Employee_Person_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES person.person (businessentityid);

COMMENT ON TABLE humanresources.employee IS 'Employee information such as salary, department, and title.';
COMMENT ON COLUMN humanresources.employee.businessentityid IS 'Primary key for Employee records.  Foreign key to BusinessEntity.BusinessEntityID.';
COMMENT ON COLUMN humanresources.employee.nationalidnumber IS 'Unique national identification number such as a social security number.';
COMMENT ON COLUMN humanresources.employee.loginid IS 'Network login.';
COMMENT ON COLUMN humanresources.employee.jobtitle IS 'Work title such as Buyer or Sales Representative.';
COMMENT ON COLUMN humanresources.employee.birthdate IS 'Date of birth.';
COMMENT ON COLUMN humanresources.employee.maritalstatus IS 'M = Married, S = Single';
COMMENT ON COLUMN humanresources.employee.gender IS 'M = Male, F = Female';
COMMENT ON COLUMN humanresources.employee.hiredate IS 'Employee hired on this date.';
COMMENT ON COLUMN humanresources.employee.salariedflag IS 'Job classification. 0 = Hourly, not exempt from collective bargaining. 1 = Salaried, exempt from collective bargaining.';
COMMENT ON COLUMN humanresources.employee.vacationhours IS 'Number of available vacation hours.';
COMMENT ON COLUMN humanresources.employee.sickleavehours IS 'Number of available sick leave hours.';
COMMENT ON COLUMN humanresources.employee.currentflag IS '0 = Inactive, 1 = Active';
COMMENT ON COLUMN humanresources.employee.organizationnode IS 'Where the employee is located in corporate hierarchy.';
