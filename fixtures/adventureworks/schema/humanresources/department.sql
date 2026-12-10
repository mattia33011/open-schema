CREATE TABLE humanresources.department (
  departmentid serial NOT NULL,
  name "Name" NOT NULL,
  groupname "Name" NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Department_DepartmentID" PRIMARY KEY (departmentid)
);

COMMENT ON TABLE humanresources.department IS 'Lookup table containing the departments within the Adventure Works Cycles company.';
COMMENT ON COLUMN humanresources.department.departmentid IS 'Primary key for Department records.';
COMMENT ON COLUMN humanresources.department.name IS 'Name of the department.';
COMMENT ON COLUMN humanresources.department.groupname IS 'Name of the group to which the department belongs.';
