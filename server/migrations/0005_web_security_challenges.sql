CREATE TABLE web_security_challenges (
    id UUID PRIMARY KEY,
    session_hash BYTEA NOT NULL REFERENCES web_sessions(token_hash) ON DELETE CASCADE,
    action JSONB NOT NULL,
    state BYTEA NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX web_security_challenges_expiry ON web_security_challenges (expires_at);
CREATE INDEX web_security_challenges_session ON web_security_challenges (session_hash);
