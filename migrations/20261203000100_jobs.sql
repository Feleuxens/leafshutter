-- Background jobs, claimed by `leafshutter worker` with FOR UPDATE SKIP LOCKED.
-- Successful jobs are deleted; the table holds queued, running and failed ones.
-- Payloads hold IDs, never file contents or personal data.

CREATE TABLE jobs (
    id                uuid PRIMARY KEY,
    kind              text NOT NULL,
    payload           jsonb NOT NULL DEFAULT '{}',
    status            text NOT NULL DEFAULT 'queued'
                      CHECK (status IN ('queued', 'running', 'failed')),
    -- Higher runs first.
    priority          smallint NOT NULL DEFAULT 0,
    -- 0 to 1, reported by the running job.
    progress          real CHECK (progress BETWEEN 0 AND 1),
    attempts          integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    run_after         timestamptz NOT NULL DEFAULT now(),
    -- While running: when another worker may take the job over.
    lease_expires_at  timestamptz,
    -- While running: the worker process holding the lease.
    locked_by         text,
    last_error        text,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    CHECK ((status = 'running') = (lease_expires_at IS NOT NULL AND locked_by IS NOT NULL))
);

CREATE INDEX jobs_claim_idx ON jobs (priority DESC, run_after, id)
    WHERE status IN ('queued', 'running');
CREATE INDEX jobs_failed_idx ON jobs (updated_at DESC) WHERE status = 'failed';
