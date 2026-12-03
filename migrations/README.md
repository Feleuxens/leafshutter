# Migrations

SQL migrations, applied in order by `leafshutter migrate` and embedded in the
binary at build time. Name new files `YYYYMMDDHHMMSS_description.sql`.

Once a release exists, this history is append-only: never edit or reorder a
released migration. Before the first release, the baseline migration may still
be edited directly.
