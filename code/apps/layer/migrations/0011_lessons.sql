-- Lessons (LESN-1): what working on a repository taught, kept until Work on
-- lessons turns them into changes in it. Kept by the repository's remote key,
-- as notes are. `taken_by` is the Lessons task working on one (LESN-7).
CREATE TABLE lessons (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    repo text NOT NULL,
    text text NOT NULL,
    evidence text NOT NULL DEFAULT '',
    source text NOT NULL DEFAULT '',
    written_at timestamptz NOT NULL DEFAULT now(),
    taken_by text,
    taken_name text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX lessons_workspace_repo_idx ON lessons (workspace_id, repo);
