-- The network key in force when each password was set (see sync_state.key_epoch). A PC removed
-- from the network keeps the passwords of that day: an administrator whose password is older
-- than the key can no longer add or reconnect a PC with it.
ALTER TABLE local_accounts ADD COLUMN password_epoch INTEGER NOT NULL DEFAULT 1;
