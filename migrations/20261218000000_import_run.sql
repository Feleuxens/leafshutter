-- The import job that brings files over is `import_run` for every source,
-- no longer `import_copy`. Queued jobs and stored worker limits follow.
UPDATE jobs SET kind = 'import_run' WHERE kind = 'import_copy';

UPDATE settings
SET value = (value - 'import_copy') || jsonb_build_object('import_run', value -> 'import_copy')
WHERE key = 'worker.concurrency' AND value ? 'import_copy';
