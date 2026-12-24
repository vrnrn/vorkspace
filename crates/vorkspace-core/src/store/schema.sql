CREATE TABLE sessions (
 -- IDs leave this table in action receipts and local links. Never reuse a committed ID.
 id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id BETWEEN 1 AND 9007199254740991), cwd TEXT NOT NULL, harness TEXT NOT NULL,
 preferences TEXT NOT NULL DEFAULT '{}',
 model TEXT AS (json_extract(preferences,'$.model')) STORED,
 title TEXT NOT NULL, provider_session_id TEXT,
 created_at INTEGER NOT NULL,
 updated_at INTEGER NOT NULL, context_used INTEGER, context_window INTEGER,
 archived INTEGER NOT NULL DEFAULT 0,
 has_messages INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX sessions_cwd_updated_idx ON sessions(cwd,updated_at DESC);
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

-- Revisions change in the same transaction as the blocks, including deletes
-- and direct updates by a second connection. The index stores no display text.
CREATE TABLE session_history_revisions (
 session_id INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
 revision INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TRIGGER session_created AFTER INSERT ON sessions BEGIN
 INSERT INTO session_history_revisions(session_id) VALUES(NEW.id);
END;
CREATE TABLE session_blocks (
 session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
 block_id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position >= 0),
 block_json TEXT NOT NULL, turn_key INTEGER,
 starts_turn INTEGER NOT NULL, row_start INTEGER NOT NULL CHECK(row_start >= 0),
 row_count INTEGER NOT NULL CHECK(row_count >= 0),
 PRIMARY KEY(session_id,block_id)
);
CREATE UNIQUE INDEX session_blocks_order ON session_blocks(session_id,position);
CREATE INDEX session_blocks_rows ON session_blocks(session_id,row_start,position) WHERE row_count>0;
CREATE INDEX session_blocks_users ON session_blocks(session_id,turn_key) WHERE turn_key IS NOT NULL;
CREATE INDEX session_blocks_provider_turn ON session_blocks(session_id,json_extract(block_json,'$.turn.provider_turn_id')) WHERE turn_key IS NOT NULL;
CREATE INDEX session_blocks_compaction ON session_blocks(session_id,position)
 WHERE instr(block_json, 'contextCompaction')>0;
CREATE INDEX session_blocks_turns ON session_blocks(session_id,position) WHERE starts_turn=1;
CREATE TRIGGER block_owner BEFORE UPDATE OF session_id ON session_blocks
WHEN OLD.session_id IS NOT NEW.session_id BEGIN
 SELECT RAISE(ABORT,'History ownership cannot be changed');
END;
CREATE TRIGGER block_inserted AFTER INSERT ON session_blocks BEGIN
 UPDATE session_history_revisions SET revision=revision+1
 WHERE session_id=NEW.session_id;
END;
CREATE TRIGGER block_updated AFTER UPDATE ON session_blocks BEGIN
 UPDATE session_history_revisions SET revision=revision+1 WHERE session_id=NEW.session_id;
END;
CREATE TRIGGER block_deleted AFTER DELETE ON session_blocks BEGIN
 UPDATE session_history_revisions SET revision=revision+1 WHERE session_id=OLD.session_id;
END;

-- Keep report text out of Bot edits, session preparation and listings.
CREATE TABLE bot_documents (
 bot_id TEXT NOT NULL, id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL,
 summary TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 body TEXT NOT NULL, PRIMARY KEY(bot_id,id)
);
CREATE TABLE app_command_receipts (
 caller_session_id INTEGER NOT NULL, request_id TEXT NOT NULL,
 fingerprint TEXT NOT NULL, phase TEXT NOT NULL CHECK(phase IN ('admitted','settled')),
 result_json TEXT, card_json TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(caller_session_id,request_id)
);
CREATE INDEX app_command_cards ON app_command_receipts(caller_session_id)
 WHERE card_json IS NOT NULL;

CREATE TABLE composer_attachment_processes (owner_instance TEXT PRIMARY KEY, owner_pid INTEGER NOT NULL);
CREATE TABLE composer_drafts (
 session_id INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
 message_id TEXT NOT NULL, payload_json TEXT NOT NULL
);
-- Retain attempt identities after deletion so commands cannot be replayed.
CREATE TABLE local_submissions (
 attempt_id TEXT PRIMARY KEY, user_turn_id TEXT NOT NULL, session_id INTEGER NOT NULL,
 signature TEXT NOT NULL, user_turn_json TEXT,
 phase TEXT NOT NULL CHECK(phase IN ('reserved','dispatching','accepted','settled','uncertain')),
 outcome TEXT, error TEXT, owner_pid INTEGER NOT NULL, owner_instance TEXT NOT NULL,
 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE INDEX local_submissions_session_idx ON local_submissions(session_id,created_at);
CREATE INDEX local_submissions_message_idx ON local_submissions(session_id,user_turn_id);

-- A late autosave or a closed window must not restore a message that was sent.
CREATE VIEW unsent_drafts AS SELECT * FROM composer_drafts d WHERE NOT EXISTS (
 SELECT 1 FROM local_submissions s WHERE s.session_id=d.session_id AND s.user_turn_id=d.message_id
 AND (s.phase IN ('reserved','dispatching','accepted','uncertain') OR s.outcome IN ('completed','interrupted'))
);
CREATE INDEX local_submissions_unfinished_idx ON local_submissions(session_id)
 WHERE phase IN ('reserved','dispatching','accepted');

-- All durable places that can own a pasted file. The sparse indexes let cleanup
-- skip historical tool output and settled prompts that never referenced the cache.
CREATE INDEX block_attachments ON session_blocks(session_id)
 WHERE instr(block_json, 'composer-attachments') > 0;
CREATE INDEX submission_attachments ON local_submissions(session_id)
 WHERE instr(user_turn_json, 'composer-attachments') > 0;

CREATE VIEW attachment_sources(payload) AS
 SELECT payload_json FROM composer_drafts
 UNION ALL SELECT value FROM settings
 UNION ALL SELECT body FROM bot_documents WHERE instr(body, 'composer-attachments') > 0
 UNION ALL SELECT summary FROM bot_documents WHERE instr(summary, 'composer-attachments') > 0
 UNION ALL SELECT title FROM bot_documents WHERE instr(title, 'composer-attachments') > 0
 UNION ALL SELECT preferences FROM sessions
 UNION ALL SELECT result_json FROM app_command_receipts WHERE result_json IS NOT NULL
 UNION ALL SELECT card_json FROM app_command_receipts
 WHERE card_json IS NOT NULL AND instr(card_json, 'composer-attachments') > 0
 UNION ALL SELECT user_turn_json FROM local_submissions WHERE instr(user_turn_json, 'composer-attachments') > 0
 UNION ALL SELECT block_json FROM session_blocks WHERE instr(block_json, 'composer-attachments') > 0;
