# open-schema

A visual database modeller that keeps the schema as SQL in Git and aligned with real databases.

## Language

**Native dialect**:
The SQL dialect a Project's schema files are written in: that of its own database. A Project has exactly one, fixed when it is created.
_Avoid_: Base dialect, target dialect

**Native option**:
A detail of a table, column or constraint that only its native dialect has, kept as written.
_Avoid_: Vendor extension, extra, table option

**OpenSchema Model**:
The neutral description of a schema that every conversion between dialects passes through: PostgreSQL's concepts, extended with those other databases share. It has no syntax and is never written to a file.
_Avoid_: OpenSchemaSQL, intermediate SQL, custom dialect

**Shared attribute**:
A concept PostgreSQL lacks, added to the OpenSchema Model under one name for every database that has it.
_Avoid_: Vendor attribute, MySQL attribute

**Conversion**:
The explicit translation of a schema from one native dialect to another, with a report of what is exact, approximated or not converted.
_Avoid_: Sync, migration, export

**Component**:
The part of open-schema that connects to one database, downloaded on request when it is too heavy to be in the app.
_Avoid_: Plugin, extension, add-on

**Comment**:
The description of a table or column, for people to read. It belongs to the Project; a database holds a copy only if its dialect has comments.
_Avoid_: Note, SQL comment

**Driver**:
The part that talks to one kind of database: it connects, reads and executes, without deciding which SQL to run.
_Avoid_: Connector, adapter, backend

**Capability**:
Something a dialect declares it has or lacks, because it changes what people see or which path is taken.
_Avoid_: Feature flag, dialect check
