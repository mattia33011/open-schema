CREATE TABLE humanresources.employeedepartmenthistory (
  businessentityid integer NOT NULL,
  departmentid smallint NOT NULL,
  shiftid smallint NOT NULL,
  startdate date NOT NULL,
  enddate date,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "CK_EmployeeDepartmentHistory_EndDate" CHECK (enddate >= startdate OR enddate IS NULL),
  CONSTRAINT "PK_EmployeeDepartmentHistory_BusinessEntityID_StartDate_Departm" PRIMARY KEY (businessentityid, startdate, departmentid, shiftid)
);

ALTER TABLE humanresources.employeedepartmenthistory ADD CONSTRAINT "FK_EmployeeDepartmentHistory_Department_DepartmentID"
  FOREIGN KEY (departmentid) REFERENCES humanresources.department (departmentid);

ALTER TABLE humanresources.employeedepartmenthistory ADD CONSTRAINT "FK_EmployeeDepartmentHistory_Employee_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES humanresources.employee (businessentityid);

ALTER TABLE humanresources.employeedepartmenthistory ADD CONSTRAINT "FK_EmployeeDepartmentHistory_Shift_ShiftID"
  FOREIGN KEY (shiftid) REFERENCES humanresources.shift (shiftid);

COMMENT ON TABLE humanresources.employeedepartmenthistory IS 'Employee department transfers.';
COMMENT ON COLUMN humanresources.employeedepartmenthistory.businessentityid IS 'Employee identification number. Foreign key to Employee.BusinessEntityID.';
COMMENT ON COLUMN humanresources.employeedepartmenthistory.departmentid IS 'Department in which the employee worked including currently. Foreign key to Department.DepartmentID.';
COMMENT ON COLUMN humanresources.employeedepartmenthistory.shiftid IS 'Identifies which 8-hour shift the employee works. Foreign key to Shift.Shift.ID.';
COMMENT ON COLUMN humanresources.employeedepartmenthistory.startdate IS 'Date the employee started work in the department.';
COMMENT ON COLUMN humanresources.employeedepartmenthistory.enddate IS 'Date the employee left the department. NULL = Current department.';
