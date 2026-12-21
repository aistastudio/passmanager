-- Оставляем только последний код при миграции.
DELETE FROM email_codes a USING email_codes b
WHERE a.user_id = b.user_id AND (a.created_at, a.id) < (b.created_at, b.id);
CREATE UNIQUE INDEX one_email_code_per_user ON email_codes(user_id);
ALTER TABLE email_codes ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
