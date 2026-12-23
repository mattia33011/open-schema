CREATE TABLE school.enrolment (
  student_id bigint NOT NULL,
  course_id bigint NOT NULL,
  grade smallint,
  CONSTRAINT enrolment_pkey PRIMARY KEY (student_id, course_id),
  CONSTRAINT enrolment_grade_check CHECK (grade BETWEEN 18 AND 30)
);

ALTER TABLE school.enrolment ADD CONSTRAINT enrolment_student_id_fkey
  FOREIGN KEY (student_id) REFERENCES school.student (id) ON DELETE CASCADE;

ALTER TABLE school.enrolment ADD CONSTRAINT enrolment_course_id_fkey
  FOREIGN KEY (course_id) REFERENCES school.course (id);

CREATE INDEX enrolment_course_idx ON school.enrolment (course_id);
