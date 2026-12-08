-- System metrics (Server → Metrics): one row per sample, and one per 5-minute point once the
-- samples are older than a day. NULL: not measured (no card, or the value couldn't be read).
CREATE TABLE system_metrics (
    -- Unix ms: when the sample was taken, or where its 5-minute point starts.
    at                INTEGER NOT NULL,
    -- Seconds the row stands for: the sample interval, or 300 for a 5-minute point.
    span              INTEGER NOT NULL CHECK (span > 0),
    -- Percent of the processor time the server's environment may use.
    cpu               REAL,
    -- Bytes.
    memory_used       INTEGER,
    memory_total      INTEGER,
    -- Percent.
    gpu_busy          REAL,
    -- Bytes.
    gpu_memory_used   INTEGER,
    gpu_memory_total  INTEGER,
    -- Bytes per second the server received and sent over HTTP.
    received          REAL,
    sent              REAL
);

-- Reading a time range, and deleting what is past the retention.
CREATE INDEX system_metrics_at ON system_metrics (at);
-- Finding the samples to average into 5-minute points.
CREATE INDEX system_metrics_span_at ON system_metrics (span, at);
