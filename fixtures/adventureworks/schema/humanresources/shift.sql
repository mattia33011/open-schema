CREATE TABLE humanresources.shift (
  shiftid serial NOT NULL,
  name "Name" NOT NULL,
  starttime time NOT NULL,
  endtime time NOT NULL,
  modifieddate timestamp DEFAULT now() NOT NULL,
  CONSTRAINT "PK_Shift_ShiftID" PRIMARY KEY (shiftid)
);

COMMENT ON TABLE humanresources.shift IS 'Work shift lookup table.';
COMMENT ON COLUMN humanresources.shift.shiftid IS 'Primary key for Shift records.';
COMMENT ON COLUMN humanresources.shift.name IS 'Shift description.';
COMMENT ON COLUMN humanresources.shift.starttime IS 'Shift start time.';
COMMENT ON COLUMN humanresources.shift.endtime IS 'Shift end time.';
