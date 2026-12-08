# Сервер синхронизации Passmanager

Прототип этапа 0: хранит зашифрованные файлы KDBX и метаданные ревизий.
Содержимое баз сервер не расшифровывает. Аккаунтов пока нет: доступ по общему токену.

## Запуск

```bash
docker compose up -d postgres minio minio-init

cd server
DATABASE_URL='postgres://passmanager:passmanager@localhost:55432/passmanager' \
SHARED_TOKEN='замените-на-длинный-токен' \
BLOB_BACKEND=s3 \
S3_ENDPOINT='http://localhost:59000' \
S3_BUCKET=passmanager \
S3_ACCESS_KEY=passmanager \
S3_SECRET_KEY=passmanager-secret \
BIND=127.0.0.1:8787 \
cargo run
```

Хранилище может быть локальной папкой: `BLOB_BACKEND=fs BLOB_FS_ROOT=./data/blobs`.

## API v1

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/v1/health` | проверка живости (без токена) |
| GET | `/v1/config` | публичная конфигурация (без токена) |
| POST | `/v1/vaults` | создать базу: тело — первый блоб |
| GET | `/v1/vaults` | список баз |
| GET | `/v1/vaults/{id}` | метаданные базы |
| GET | `/v1/vaults/{id}/blob?revision=N` | блоб (по умолчанию текущая ревизия) |
| PUT | `/v1/vaults/{id}/blob` | новая ревизия: `If-Match: N` или `If-Match: *` |
| GET | `/v1/vaults/{id}/revisions` | история ревизий |
| POST | `/v1/vaults/{id}/revisions/{n}/restore` | восстановить ревизию |
| DELETE | `/v1/vaults/{id}` | удалить базу |

Заголовки: `Authorization: Bearer <SHARED_TOKEN>`, `X-Content-Sha256` (обязателен при загрузке),
`X-Device-Id`, `X-Vault-Name` (название базы, percent-encoded).

Ответы на загрузку: `200` — ревизия создана; `409` с `error.currentRevision` — на сервере
уже другая ревизия; `428` — не передан `If-Match`; `400` — контрольная сумма тела не совпала.

## Тесты

```bash
docker compose up -d postgres
cd server && cargo test
```

Тесты клиента (`src-tauri/tests/sync.rs`, `src-tauri/tests/sync_ipc.rs`) поднимают этот сервер
в процессе теста и работают с той же базой Postgres.
