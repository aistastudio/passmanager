# Сервер синхронизации Passmanager

Этап 1: аккаунты OPAQUE, устройства, квоты тарифов, журнал и админ-панель.
Содержимое баз и названия сервер не расшифровывает: он хранит зашифрованные файлы KDBX
и шифротексты названий.

## Переход с прототипа без аккаунтов

При запуске сервер проверяет наличие старых баз без владельца. Если такие базы есть, обновление останавливается до миграции `0002_accounts.sql`. Не запускайте этот SQL-файл вручную или через `sqlx migrate run` на данных прототипа. Он удаляет старые базы и их ревизии.

Сохраните копии KDBX, резервную копию PostgreSQL и хранилища объектов. Для новой версии используйте отдельную пустую БД и отдельное хранилище объектов. Создайте аккаунт и заново привяжите локальные файлы. Сохраните старый сервер и его резервные копии до проверки переноса.

## Запуск

```bash
docker compose up -d postgres minio minio-init

# Статические файлы админ-панели
cd admin && pnpm install && pnpm build && cd ..

cd server
DATABASE_URL='postgres://passmanager:passmanager@localhost:55432/passmanager' \
BLOB_BACKEND=s3 \
S3_ENDPOINT='http://localhost:59000' \
S3_BUCKET=passmanager \
S3_ACCESS_KEY=passmanager \
S3_SECRET_KEY=passmanager-secret \
BIND=127.0.0.1:18787 \
ADMIN_RP_ID=localhost \
ADMIN_RP_ORIGIN='http://localhost:18787' \
ADMIN_STATIC_DIR=../admin/dist \
cargo run
```

Хранилище может быть локальной папкой: `BLOB_BACKEND=fs BLOB_FS_ROOT=./data/blobs`.

Переменные окружения:

| Переменная | Назначение |
| --- | --- |
| `BIND` | адрес API (по умолчанию `127.0.0.1:8787`) |
| `ADMIN_BIND` | отдельный адрес панели. При его настройке основной API отвечает 404 на всю ветку `/admin`. Без него панель работает на основном адресе по пути `/admin/` |
| `DATABASE_URL` | подключение к Postgres |
| `MAX_BLOB_BYTES` | предел размера файла |
| `BLOB_BACKEND` | `fs` или `s3`; `BLOB_FS_ROOT`, `S3_ENDPOINT`, `S3_BUCKET`, `S3_ACCESS_KEY`, `S3_SECRET_KEY`, `S3_REGION`, `S3_PREFIX` |
| `ACCESS_TOKEN_TTL_SECS` | время жизни токена доступа (по умолчанию 15 минут) |
| `ADMIN_SESSION_TTL_SECS` | время жизни сессии администратора (по умолчанию 30 минут) |
| `ADMIN_RP_ID`, `ADMIN_RP_ORIGIN` | идентификатор и адрес, на которых браузер регистрирует passkey |
| `ADMIN_STATIC_DIR` | папка со статическими файлами панели |
| `PUBLIC_URL` | публичный адрес сервера для писем |
| `OPAQUE_SETUP`, `EMAIL_PEPPER`, `EMAIL_KEY` | секреты в Base64; если не заданы, создаются один раз и хранятся в таблице `server_secrets` |
| `SMTP_HOST`, `SMTP_PORT` | сервер SMTP с TLS с начала соединения, по умолчанию порт 465 |
| `SMTP_USERNAME`, `SMTP_PASSWORD`, `SMTP_FROM` | реквизиты SMTP и адрес отправителя |

### Подтверждение почты

Настройте SMTP в окружении процесса и перезапустите сервер перед включением подтверждения в панели. Если подтверждение уже включено, сервер требует настройки SMTP при запуске. Для проверки реальной доставки зарегистрируйте тестовый аккаунт в своём окружении. Код действует 15 минут и допускает пять попыток. Новый код заменяет предыдущий. На аккаунт разрешены три отправки и десять проверок в минуту. Дополнительно действует общий лимит аутентификации для IP-адреса подключения.

При старте автоматически применяется миграция `0003_email_attempts.sql`. Она оставляет последний код каждого пользователя. Перед обновлением сделайте резервную копию БД.

## Администратор

```bash
cargo run -- admin add admin@example.com --role admin   # выдаёт одноразовый токен на 24 часа
cargo run -- admin list
```

В рабочем окружении настройте HTTPS на обратном прокси и укажите внешний HTTPS-адрес панели в `ADMIN_RP_ORIGIN`. Это включает флаг Secure для cookie с областью `/admin`. Откройте `https://<адрес>/admin/?token=<токен>`, создайте passkey и войдите.
Роли: `viewer` (статистика и журнал), `operator` (конфигурация), `admin` (планы и пользователи).

## API v1

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/v1/health`, `/v1/config` | проверка живости и публичная конфигурация |
| POST | `/v1/auth/register/start`, `/v1/auth/register/finish` | регистрация OPAQUE |
| POST | `/v1/auth/login/start`, `/v1/auth/login/finish` | вход OPAQUE |
| POST | `/v1/auth/refresh` | новый токен доступа по токену устройства |
| POST | `/v1/auth/verify`, `/v1/auth/verify/resend` | подтверждение почты |
| GET, PATCH, DELETE | `/v1/devices`, `/v1/devices/{id}` | список, переименование, отзыв устройств |
| GET, DELETE | `/v1/account` | сведения об аккаунте, удаление аккаунта |
| POST, GET | `/v1/vaults` | создать базу, список баз |
| GET, DELETE | `/v1/vaults/{id}` | метаданные, удаление |
| GET, PUT | `/v1/vaults/{id}/blob` | блоб; загрузка с `If-Match: N` или `If-Match: *` |
| GET | `/v1/vaults/{id}/revisions` | история ревизий |
| POST | `/v1/vaults/{id}/revisions/{n}/restore` | восстановление ревизии |

Запросы к базам, устройствам и аккаунту выполняются с токеном доступа
(`Authorization: Bearer …`). Ответы на загрузку: `200` — ревизия создана,
`409` с `error.currentRevision` — на сервере другая ревизия, `428` — нет `If-Match`.

Админ-панель: `/admin/api/*`, сессия в HttpOnly-cookie, изменяющие запросы требуют
заголовок `X-Admin-Request`.

## Тесты

В корне проекта установите зависимости через `pnpm install --frozen-lockfile` и `pnpm --dir admin install --frozen-lockfile`. Укажите в `DATABASE_URL` отдельную тестовую БД PostgreSQL. Скрипт `./scripts/check.sh` проверяет в том числе раздачу JS и CSS из production-сборки по адресам в HTML. Для серверного прогона отдельно выполните следующие команды из корня проекта.

```bash
pnpm --dir admin build
ADMIN_TEST_DIST="$PWD/admin/dist" cargo test --locked --manifest-path server/Cargo.toml -- --include-ignored
```

Тесты создают и удаляют схемы, используют временные файлы и тестовый почтовый канал. Не указывайте рабочую БД.
