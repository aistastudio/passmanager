-- Этап 0: один владелец на весь сервер (общий токен), без аккаунтов и устройств.
CREATE TABLE IF NOT EXISTS vaults (
    id UUID PRIMARY KEY,
    -- Название базы. На этапе 0 приходит от клиента как есть; шифрование метаданных — этап 2.
    name TEXT NOT NULL DEFAULT '',
    current_revision BIGINT NOT NULL CHECK (current_revision >= 1),
    size BIGINT NOT NULL CHECK (size >= 0),
    sha256 TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Каждая ревизия — неизменяемый объект в хранилище блобов.
CREATE TABLE IF NOT EXISTS revisions (
    vault_id UUID NOT NULL REFERENCES vaults (id) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK (revision >= 1),
    object_key TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size BIGINT NOT NULL CHECK (size >= 0),
    device_id TEXT NOT NULL DEFAULT '',
    restored_from BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (vault_id, revision)
);

CREATE INDEX IF NOT EXISTS revisions_vault_created_idx ON revisions (vault_id, created_at DESC);
