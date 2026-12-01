-- Existing successful probes are refreshed on the next scan without blocking playback.
ALTER TABLE media_files ADD COLUMN probe_metadata_at INTEGER;
ALTER TABLE media_streams ADD COLUMN is_commentary INTEGER NOT NULL DEFAULT 0;

CREATE TABLE media_chapters (
    file_id INTEGER NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    chapter_order INTEGER NOT NULL,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    title TEXT,
    PRIMARY KEY (file_id, chapter_order)
);
