-- Running workers report here, every half minute, which limits they use and
-- which of them an environment variable fixes. The admin area's Server
-- section shows it; rows of workers that stopped reporting go after a day.
CREATE TABLE workers (
    id          text PRIMARY KEY,
    version     text NOT NULL,
    started_at  timestamptz NOT NULL DEFAULT now(),
    seen_at     timestamptz NOT NULL DEFAULT now(),
    settings    jsonb NOT NULL
);
