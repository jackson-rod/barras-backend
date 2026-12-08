-- One row per attempt of a scheduled job, and per connection of a feed: barras-ingest's runner
-- writes it when the attempt starts and again when it ends (ADR-0013). The catch-up check reads a
-- job's last success from it, and a daily job deletes the runs older than 90 days.
CREATE TABLE barras.ingest_runs (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- The job's name: snake_case and stable, the name its lock and its metrics use too.
    job text NOT NULL,
    -- 1 for the first try of a slot: each retry is a row of its own.
    attempt smallint NOT NULL,
    -- The scheduled time this run serves.
    slot timestamptz NOT NULL,
    started_at timestamptz NOT NULL,
    -- Null while it runs.
    finished_at timestamptz,
    -- The four outcomes the runner writes and the adapter's mapper reads, and no other, so that
    -- no row holds one that no run reads as. A CHECK rather than an enum type: a value of an enum
    -- type can never be dropped, while a CHECK is replaced in one migration.
    outcome text NOT NULL CHECK (outcome IN ('running', 'succeeded', 'failed', 'interrupted')),
    -- The job's or the provider's stable code when it failed: never a message or a body, which
    -- could quote what a source sent.
    error_code text,
    -- A random id each process takes at start, to tell instances apart.
    instance uuid NOT NULL
);

-- The catch-up check reads a job's latest success, and a job's history lists its runs newest
-- first: each reads this index from the start of the job's entries.
CREATE INDEX ingest_runs_job_started_at_idx ON barras.ingest_runs (job, started_at DESC);
