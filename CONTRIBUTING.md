# Contributing to Passmanager

Start with the [desktop setup](README.md#get-started). Use a disposable vault, fictional accounts and a separate test server. For vulnerabilities follow [SECURITY.md](SECURITY.md).

## Small changes

1. Describe the affected workflow and the expected result.
2. Keep the patch focused. Add a regression test for behavior changes.
3. For interface changes check English and Russian. Keep stored KDBX fields and protocol values independent of display labels.
4. Run the relevant checks below. Include their results and any untested platforms in the pull request.

## Checks

From the repository root, with Node.js 24 and pnpm 12.30.1 installed, run the following commands.

```sh
pnpm install --frozen-lockfile
pnpm --dir admin install --frozen-lockfile
pnpm test
pnpm build
pnpm --dir admin build
```

The full suite also needs the Tauri toolchain, Rust, the WebAssembly target, wasm-bindgen and a **dedicated disposable PostgreSQL database**. The tests create and drop schemas. Set `DATABASE_URL` to that database in your shell.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.114 --locked --root ./server/target/web-tools
./scripts/check.sh
```

To check the deployment image, run `docker compose config --quiet` and `docker compose build server`. The GitHub workflow checks the UI, sync protocol and Docker build. Native integration tests run through the local script. Successful Touch ID authentication requires a manual check on a compatible Mac.

The only tracked vault is a synthetic [KeePassXC fixture](src-tauri/tests/fixtures/keepassxc31.kdbx) with the public password `test`. The [fixture script](scripts/make_fixture.sh) replaces it. Run it only when intentionally changing the fixture.

## Участие в проекте

Начните с [настройки приложения](README.ru.md#начало-работы). Используйте отдельную тестовую базу, вымышленные аккаунты и тестовый сервер. Об уязвимостях сообщайте по [инструкции](SECURITY.md).

Опишите сценарий и ожидаемый результат. Для исправлений добавьте регрессионный тест. При изменении интерфейса проверьте русский и английский языки. Не меняйте ключи полей KDBX и значения протокола при переводе подписей.

Команды проверки приведены выше. Для полного прогона укажите в `DATABASE_URL` отдельную временную PostgreSQL без рабочих данных. Тесты создают и удаляют схемы. Приложите результаты к запросу на слияние и отметьте непроверенные платформы. Для проверки успешного входа через Touch ID нужен совместимый Mac.
