-- Этап 1: аккаунты OPAQUE, устройства, журнал, конфигурация, планы, администраторы.
--
-- Данные этапа 0 (общий токен, без владельца) не переносятся: у баз нет пользователя.

DELETE FROM vaults;

CREATE TABLE users (
    id UUID PRIMARY KEY,
    -- HMAC-SHA256 нормализованной почты с секретом сервера: уникальность и поиск без открытого адреса.
    email_hash BYTEA NOT NULL UNIQUE,
    -- Почта, зашифрованная ключом сервера: нужна только для отправки писем.
    email_encrypted TEXT NOT NULL,
    -- Запись регистрации OPAQUE: пароля здесь нет.
    opaque_registration BYTEA NOT NULL,
    email_verified BOOLEAN NOT NULL DEFAULT FALSE,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'blocked')),
    plan_id TEXT NOT NULL DEFAULT 'free',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_login_at TIMESTAMPTZ
);

CREATE TABLE devices (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- SHA-256 долгоживущего токена устройства.
    token_hash BYTEA NOT NULL UNIQUE,
    -- Название устройства, зашифрованное клиентом ключом метаданных.
    name_encrypted TEXT NOT NULL DEFAULT '',
    platform TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);
CREATE INDEX devices_user_idx ON devices (user_id);

-- Короткоживущие токены доступа; отзыв устройства закрывает доступ сразу.
CREATE TABLE access_tokens (
    token_hash BYTEA PRIMARY KEY,
    device_id UUID NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX access_tokens_expires_idx ON access_tokens (expires_at);

-- Состояние незавершённого входа OPAQUE.
CREATE TABLE login_sessions (
    id UUID PRIMARY KEY,
    user_id UUID REFERENCES users (id) ON DELETE CASCADE,
    state BYTEA NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE email_codes (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash BYTEA NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE vaults ADD COLUMN user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE;
CREATE INDEX vaults_user_idx ON vaults (user_id);

CREATE TABLE audit_log (
    id BIGSERIAL PRIMARY KEY,
    user_id UUID REFERENCES users (id) ON DELETE SET NULL,
    device_id UUID,
    action TEXT NOT NULL,
    details JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_user_created_idx ON audit_log (user_id, created_at DESC);
CREATE INDEX audit_log_created_idx ON audit_log (created_at DESC);

-- Конфигурация сервера, меняется из админ-панели без перезапуска.
CREATE TABLE server_config (
    key TEXT PRIMARY KEY,
    value JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Секреты сервера: ключевой материал OPAQUE, секрет хеша почты, ключ шифрования почты.
CREATE TABLE server_secrets (
    key TEXT PRIMARY KEY,
    value BYTEA NOT NULL
);

CREATE TABLE plans (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    quotas JSONB NOT NULL,
    sort_order INT NOT NULL DEFAULT 0
);

INSERT INTO plans (id, name, quotas, sort_order) VALUES
    ('free', 'Бесплатный',
     '{"maxDevices": 2, "maxVaults": 2, "maxVaultBytes": 10485760, "maxRevisions": 10, "retentionDays": 7}', 0),
    ('pro', 'Платный',
     '{"maxDevices": 10, "maxVaults": 0, "maxVaultBytes": 104857600, "maxRevisions": 50, "retentionDays": 90}', 1),
    ('unlimited', 'Безлимитный',
     '{"maxDevices": 0, "maxVaults": 0, "maxVaultBytes": 0, "maxRevisions": 0, "retentionDays": 0}', 2);

CREATE TABLE subscriptions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    plan_id TEXT NOT NULL REFERENCES plans (id),
    status TEXT NOT NULL,
    provider TEXT NOT NULL DEFAULT '',
    expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Трафик по дням: основа для статистики в админ-панели.
CREATE TABLE usage_daily (
    day DATE NOT NULL,
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    uploads BIGINT NOT NULL DEFAULT 0,
    downloads BIGINT NOT NULL DEFAULT 0,
    bytes_in BIGINT NOT NULL DEFAULT 0,
    bytes_out BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, user_id)
);

CREATE TABLE admin_users (
    id UUID PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK (role IN ('viewer', 'operator', 'admin')),
    -- Passkey (webauthn-rs) в виде JSON; появляется после регистрации.
    passkey JSONB,
    -- Одноразовый токен для первичной регистрации passkey.
    registration_token_hash BYTEA,
    registration_expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_login_at TIMESTAMPTZ
);

CREATE TABLE admin_sessions (
    token_hash BYTEA PRIMARY KEY,
    admin_id UUID NOT NULL REFERENCES admin_users (id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE admin_audit_log (
    id BIGSERIAL PRIMARY KEY,
    admin_id UUID REFERENCES admin_users (id) ON DELETE SET NULL,
    action TEXT NOT NULL,
    params JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX admin_audit_log_created_idx ON admin_audit_log (created_at DESC);
