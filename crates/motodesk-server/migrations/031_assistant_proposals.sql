-- What the assistant proposed to change, and what a person decided. Device-local, like the
-- conversations: only the confirm route runs a proposal.
CREATE TABLE assistant_proposals (
  id TEXT PRIMARY KEY NOT NULL,
  conversation_id TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
  message_id TEXT NOT NULL,
  artifact_id TEXT NOT NULL,
  action TEXT NOT NULL,
  request_json TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  error TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT
);
