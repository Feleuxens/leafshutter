# Migrations

SQL migrations, applied in order by `leafshutter migrate` and embedded in the
binary at build time. Name new files `YYYYMMDDHHMMSS_description.sql`, with a
timestamp later than every existing file.

`20261205000000_initial.sql` is the schema of the first release. The history
is append-only: never edit or reorder a migration that is in a release; add a
new one instead.
