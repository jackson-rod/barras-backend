-- The notifications that Expo's service took and whose receipt is still to be read (BAR-57 plan R11;
-- ADR-0044): barras-ingest writes one for each message, asks for its receipt from 15 minutes after the
-- send, and forgets it once read, or 24 hours after the send, when Expo no longer keeps it: at once
-- while Expo is configured, within a day otherwise.

CREATE TABLE barras.push_tickets (
    -- The one Expo gives, by which the receipt is asked for. It reaches no phone. At most 100
    -- characters, `PushTicketId`'s own limit.
    id text PRIMARY KEY
        CONSTRAINT push_tickets_id_length_check CHECK (char_length(id) BETWEEN 1 AND 100),
    -- Whose token the message went to; never the token itself. A session deleted, its person's account
    -- included, takes the row along.
    session_id uuid NOT NULL REFERENCES barras.sessions (id) ON DELETE CASCADE,
    -- A time before the send: a token that the session kept after it is another, and stays.
    sent_at timestamptz NOT NULL
);

-- Serves the cascade that deletes a session's rows (BAR-112 plan S14).
CREATE INDEX push_tickets_session_id_idx ON barras.push_tickets (session_id);

-- Serves the job, which reads the oldest first, page after page, and forgets the old ones.
CREATE INDEX push_tickets_sent_at_id_idx ON barras.push_tickets (sent_at, id);

COMMENT ON TABLE barras.push_tickets IS
    'The notifications Expo took whose receipt is still to be read, forgotten from 24 hours after the send on.';
