CREATE TABLE humanresources.jobcandidate (
  jobcandidateid serial NOT NULL,
  businessentityid integer,
  resume xml,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_JobCandidate_JobCandidateID" PRIMARY KEY (jobcandidateid)
);

ALTER TABLE humanresources.jobcandidate ADD CONSTRAINT "FK_JobCandidate_Employee_BusinessEntityID"
  FOREIGN KEY (businessentityid) REFERENCES humanresources.employee (businessentityid);

COMMENT ON TABLE humanresources.jobcandidate IS 'Résumés submitted to Human Resources by job applicants.';
COMMENT ON COLUMN humanresources.jobcandidate.jobcandidateid IS 'Primary key for JobCandidate records.';
COMMENT ON COLUMN humanresources.jobcandidate.businessentityid IS 'Employee identification number if applicant was hired. Foreign key to Employee.BusinessEntityID.';
COMMENT ON COLUMN humanresources.jobcandidate.resume IS 'Résumé in XML format.';
