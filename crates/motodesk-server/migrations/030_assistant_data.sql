-- Data tools of the assistant. Device-local, like the conversations they belong to.

-- What the model is sent back in later messages: its own words, with placeholders where the
-- screen shows what is about a person. NULL: the same as the content.
ALTER TABLE assistant_messages ADD COLUMN model_content TEXT;
-- How the model could read the data when it wrote this answer: off, protected, full.
ALTER TABLE assistant_messages ADD COLUMN data_level TEXT;
-- Exactly what was sent to the model for this answer, and what it cost.
ALTER TABLE assistant_messages ADD COLUMN sent_json TEXT;
ALTER TABLE assistant_messages ADD COLUMN cost_usd REAL;

-- The placeholders of a conversation and what each stands for.
CREATE TABLE assistant_tokens (
  conversation_id TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
  token TEXT NOT NULL,
  category TEXT NOT NULL,
  ref_key TEXT NOT NULL,
  shown TEXT NOT NULL,
  PRIMARY KEY (conversation_id, token)
);
