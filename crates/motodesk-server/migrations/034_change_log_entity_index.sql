-- A new change to a record is dated after the changes already known for it (see
-- sync_log::dated_after_what_is_known): they are looked up by what they are about.
CREATE INDEX IF NOT EXISTS change_log_entity_idx ON change_log (entity_type, entity_id);
