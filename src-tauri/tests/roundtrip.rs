//! Интеграционные тесты на совместимость с KeePassXC.
//!
//! Эталонная база tests/fixtures/keepassxc31.kdbx собрана настоящим KeePassXC
//! (см. scripts/make_fixture.sh). Тесты проверяют чтение, конвертацию в KDBX 4.1,
//! сохранение изменений и то, что результат читается KeePassXC.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use keepass::DatabaseVersion;
use passmanager_lib::dto::{CustomFieldInput, EntryInput, GroupDto};
use passmanager_lib::vault::{Registry, open_file};

const PASSWORD: &str = "test";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("passmanager-test-{name}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn keepassxc_cli() -> Option<PathBuf> {
    [
        "/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli",
        "/opt/homebrew/bin/keepassxc-cli",
        "/usr/local/bin/keepassxc-cli",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

fn run_cli(cli: &Path, args: &[&str], stdin: &str) -> String {
    let mut child = Command::new(cli)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("keepassxc-cli должен запускаться");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("запись пароля");
    let output = child.wait_with_output().expect("ожидание keepassxc-cli");
    assert!(
        output.status.success(),
        "keepassxc-cli {:?} завершился с ошибкой: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn tree(group: &GroupDto, depth: usize, out: &mut Vec<String>) {
    out.push(format!("{}{} ({})", "  ".repeat(depth), group.name, group.entry_count));
    for child in &group.children {
        tree(child, depth + 1, out);
    }
}

/// Полный слепок содержимого базы: структура групп, все поля записей,
/// вложения (с хешем содержимого) и длина истории.
fn dump(registry: &Registry, vault_id: &str) -> Vec<String> {
    let snapshot = registry.snapshot(vault_id).expect("snapshot");
    let mut lines = Vec::new();
    let mut groups = Vec::new();
    tree(&snapshot.root, 0, &mut groups);
    lines.push(format!("groups: {groups:?}"));

    for entry in &snapshot.entries {
        let detail = registry.entry_detail(vault_id, &entry.id).expect("detail");
        let mut attachments: Vec<String> = detail
            .attachments
            .iter()
            .map(|attachment| {
                let data = registry
                    .attachment_data(vault_id, &entry.id, &attachment.name)
                    .expect("attachment data");
                format!("{}:{}:{}", attachment.name, attachment.size, fnv1a(&data))
            })
            .collect();
        attachments.sort();

        let custom: Vec<(String, String, bool)> = detail
            .custom_fields
            .iter()
            .map(|field| (field.key.clone(), field.value.clone(), field.protected))
            .collect();

        lines.push(format!(
            "{:?}",
            (
                detail.group_path,
                detail.title,
                detail.username,
                detail.password,
                detail.url,
                detail.notes,
                detail.totp,
                detail.tags,
                custom,
                attachments,
                detail.history.len(),
            )
        ));
    }

    lines.sort();
    lines
}

fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn unlocked_registry(path: &Path) -> (Registry, String) {
    let mut registry = Registry::default();
    let info = registry.add(path).expect("add");
    registry
        .install(&info.id, open_file(path, PASSWORD).expect("open"))
        .expect("install");
    (registry, info.id)
}

#[test]
fn reads_keepassxc_database() {
    let (registry, id) = unlocked_registry(&fixture());
    let snapshot = registry.snapshot(&id).expect("snapshot");

    assert_eq!(snapshot.vault.format.as_deref(), Some("KDBX3.1"));
    assert!(!snapshot.vault.can_save, "KDBX 3.1 нельзя сохранять на месте");
    assert!(!snapshot.vault.needs_upgrade);
    assert_eq!(snapshot.entries.len(), 5);

    let mut groups = Vec::new();
    tree(&snapshot.root, 0, &mut groups);
    assert!(groups.iter().any(|g| g.contains("Work")));
    assert!(groups.iter().any(|g| g.contains("Personal")));

    let github = snapshot
        .entries
        .iter()
        .find(|entry| entry.title == "GitHub")
        .expect("GitHub");
    assert_eq!(github.group_path, vec!["Work".to_string()]);
    assert_eq!(github.username, "octocat");
    assert_eq!(github.attachment_count, 1);

    let detail = registry.entry_detail(&id, &github.id).expect("detail");
    assert_eq!(detail.password, "hunter2");
    assert_eq!(detail.url, "https://github.com");
    assert_eq!(detail.notes, "line one\nline two");
    assert_eq!(detail.attachments[0].name, "hello.txt");
    assert_eq!(detail.attachments[0].size, 20);
    assert_eq!(
        registry.attachment_data(&id, &github.id, "hello.txt").expect("data"),
        b"Hello, attachments!\n"
    );

    let no_password = snapshot
        .entries
        .iter()
        .find(|entry| entry.title == "NoPassword")
        .expect("NoPassword");
    let detail = registry.entry_detail(&id, &no_password.id).expect("detail");
    assert_eq!(detail.password, "");
    assert_eq!(detail.notes, "запись без пароля");
}

#[test]
fn wrong_password_is_reported() {
    let error = open_file(&fixture(), "не тот пароль")
        .err()
        .expect("должна быть ошибка");
    assert_eq!(error.code, "wrong_password", "сообщение: {}", error.message);
}

#[test]
fn kdbx3_cannot_be_saved_in_place() {
    let (mut registry, id) = unlocked_registry(&fixture());
    let error = registry.prepare_save(&id, true).err().expect("должна быть ошибка");
    assert_eq!(error.code, "read_only");
}

#[test]
fn search_spans_all_unlocked_vaults() {
    let dir = temp_dir("search");
    let copy = dir.join("copy.kdbx");
    fs::copy(fixture(), &copy).expect("copy");

    let (mut registry, first) = unlocked_registry(&fixture());
    let second = registry.add(&copy).expect("add");
    registry
        .install(&second.id, open_file(&copy, PASSWORD).expect("open"))
        .expect("install");

    let hits = registry.search("octocat", 100);
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|hit| hit.vault_id == first));
    assert!(hits.iter().any(|hit| hit.vault_id == second.id));
    assert!(registry.search("hunter2", 100).is_empty(), "пароли не ищутся");

    registry.lock(&first).expect("lock");
    assert_eq!(
        registry.search("octocat", 100).len(),
        1,
        "заблокированные базы не ищутся"
    );
}

#[test]
fn save_as_converts_to_kdbx41_and_preserves_content() {
    let dir = temp_dir("save-as");
    let (mut registry, id) = unlocked_registry(&fixture());

    let snapshot = registry.snapshot(&id).expect("snapshot");
    let github = snapshot
        .entries
        .iter()
        .find(|entry| entry.title == "GitHub")
        .expect("GitHub")
        .clone();

    let history_before = registry.entry_detail(&id, &github.id).expect("detail").history.len();

    let detail = registry
        .update_entry(
            &id,
            &github.id,
            &EntryInput {
                title: "GitHub".into(),
                username: "octocat".into(),
                password: "hunter2".into(),
                url: "https://github.com".into(),
                notes: "line one\nline two".into(),
                totp: Some("JBSWY3DPEHPK3PXP".into()),
                tags: vec!["dev".into(), "work".into()],
                custom_fields: vec![
                    CustomFieldInput {
                        key: "Region".into(),
                        value: "eu-west".into(),
                        protected: false,
                    },
                    CustomFieldInput {
                        key: "PIN".into(),
                        value: "1234".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            },
        )
        .expect("update");
    assert!(detail.totp.as_deref().unwrap().starts_with("otpauth://"));
    assert_eq!(detail.custom_fields.len(), 2);
    assert_eq!(
        detail.history.len(),
        history_before + 1,
        "предыдущая версия попала в историю"
    );

    let before = dump(&registry, &id);

    let dest = dir.join("converted.kdbx");
    let (prepared, converted) = registry.prepare_save_as(&id, &dest).expect("save as");
    fs::write(&prepared.path, &prepared.data).expect("write");

    assert_eq!(converted.format.as_deref(), Some("KDBX4.1"));
    assert!(converted.can_save);

    let after = dump(&registry, &converted.id);
    assert_eq!(before, after, "содержимое не должно измениться при конвертации");

    // Перечитываем файл с диска — убеждаемся, что он валиден и содержит то же самое.
    let (reopened, reopened_id) = unlocked_registry(&dest);
    assert_eq!(dump(&reopened, &reopened_id), before);

    let Some(cli) = keepassxc_cli() else {
        eprintln!("keepassxc-cli не найден — сверка с KeePassXC пропущена");
        return;
    };

    let path = dest.to_str().expect("utf-8 path");
    let listing = run_cli(&cli, &["ls", "-R", "-f", "-q", path], "test\n");
    for expected in [
        "Inbox",
        "Work/GitHub",
        "Work/Expired",
        "Personal/Bank",
        "Personal/NoPassword",
    ] {
        assert!(listing.contains(expected), "KeePassXC не видит {expected}: {listing}");
    }

    let xml = run_cli(&cli, &["export", "-f", "xml", "-q", path], "test\n");
    for marker in [
        "<Key>otp</Key>",
        "JBSWY3DPEHPK3PXP",
        "<Key>Region</Key>",
        "<Key>PIN</Key>",
    ] {
        assert!(xml.contains(marker), "в XML-экспорте нет {marker}");
    }

    let exported = dir.join("hello-export.txt");
    run_cli(
        &cli,
        &[
            "attachment-export",
            "-q",
            path,
            "Work/GitHub",
            "hello.txt",
            exported.to_str().expect("utf-8 path"),
        ],
        "test\n",
    );
    assert_eq!(fs::read(&exported).expect("export"), b"Hello, attachments!\n");
}

#[test]
fn edits_history_and_recycle_bin_survive_save() {
    let dir = temp_dir("edits");
    let (mut registry, source_id) = unlocked_registry(&fixture());

    let dest = dir.join("work.kdbx");
    let (prepared, vault) = registry.prepare_save_as(&source_id, &dest).expect("save as");
    fs::write(&prepared.path, &prepared.data).expect("write");

    let snapshot = registry.snapshot(&vault.id).expect("snapshot");
    let work = snapshot
        .root
        .children
        .iter()
        .find(|group| group.name == "Work")
        .expect("группа Work");

    let created = registry
        .create_entry(
            &vault.id,
            &work.id,
            &EntryInput {
                title: "New service".into(),
                username: "user".into(),
                password: "pw".into(),
                totp: Some("otpauth://totp/New?secret=JBSWY3DPEHPK3PXP&digits=6&period=30".into()),
                ..Default::default()
            },
        )
        .expect("create");
    assert_eq!(created.password, "pw");

    let updated = registry
        .update_entry(
            &vault.id,
            &created.id,
            &EntryInput {
                title: "New service".into(),
                username: "user".into(),
                password: "pw2".into(),
                totp: Some("otpauth://totp/New?secret=JBSWY3DPEHPK3PXP&digits=6&period=30".into()),
                ..Default::default()
            },
        )
        .expect("update");
    assert_eq!(updated.password, "pw2");
    assert_eq!(updated.history.len(), 1);

    let code = registry.totp(&vault.id, &created.id).expect("totp");
    assert_eq!(code.code.len(), 6);
    assert!(code.code.chars().all(|c| c.is_ascii_digit()));
    assert!(code.remaining <= code.period);

    let inbox = snapshot
        .entries
        .iter()
        .find(|entry| entry.title == "Inbox")
        .expect("Inbox")
        .clone();
    registry.delete_entry(&vault.id, &inbox.id).expect("delete");

    let after_delete = registry.snapshot(&vault.id).expect("snapshot");
    let in_bin = after_delete
        .entries
        .iter()
        .find(|entry| entry.title == "Inbox")
        .expect("Inbox всё ещё в базе");
    assert_eq!(in_bin.group_path.last().map(String::as_str), Some("Recycle Bin"));

    let prepared = registry.prepare_save(&vault.id, false).expect("save");
    fs::write(&prepared.path, &prepared.data).expect("write");
    let info = registry.mark_saved(&vault.id, prepared.revision).expect("mark saved");
    assert!(!info.dirty);

    let (reopened, reopened_id) = unlocked_registry(&dest);
    let snap = reopened.snapshot(&reopened_id).expect("snapshot");

    let new_entry = snap
        .entries
        .iter()
        .find(|entry| entry.title == "New service")
        .expect("New service");
    let detail = reopened.entry_detail(&reopened_id, &new_entry.id).expect("detail");
    assert_eq!(detail.password, "pw2");
    assert_eq!(detail.history.len(), 1);
    assert!(detail.totp.is_some());
    assert!(reopened.totp(&reopened_id, &new_entry.id).is_ok());

    let inbox = snap.entries.iter().find(|entry| entry.title == "Inbox").expect("Inbox");
    assert_eq!(inbox.group_path.last().map(String::as_str), Some("Recycle Bin"));

    if let Some(cli) = keepassxc_cli() {
        let listing = run_cli(
            &cli,
            &["ls", "-R", "-f", "-q", dest.to_str().expect("utf-8 path")],
            "test\n",
        );
        assert!(listing.contains("Work/New service"), "{listing}");
        assert!(listing.contains("Recycle Bin/Inbox"), "{listing}");
    }
}

#[test]
fn creates_new_vault_that_keepassxc_can_open() {
    let dir = temp_dir("create");
    let path = dir.join("new.kdbx");

    let (open, data) = passmanager_lib::vault::create_database("Мои пароли", "pass-1234").expect("create");
    fs::write(&path, data).expect("write");

    let mut registry = Registry::default();
    let info = registry.install_new(path.clone(), open).expect("install");
    assert_eq!(info.format.as_deref(), Some("KDBX4.1"));
    assert!(!info.locked);
    assert!(!info.dirty);
    assert_eq!(info.entry_count, Some(0));

    let snapshot = registry.snapshot(&info.id).expect("snapshot");
    assert!(snapshot.entries.is_empty());
    assert!(
        snapshot.recycle_bin_id.is_none(),
        "корзина появится при первом удалении"
    );

    // Перечитываем с диска: пароль подходит, чужой — нет.
    let reopened = open_file(&path, "pass-1234").expect("open");
    assert_eq!(reopened.db.num_entries(), 0);
    assert_eq!(open_file(&path, "wrong").err().expect("ошибка").code, "wrong_password");

    if let Some(cli) = keepassxc_cli() {
        let info = run_cli(
            &cli,
            &["db-info", "-q", path.to_str().expect("utf-8 path")],
            "pass-1234\n",
        );
        assert!(info.contains("Argon2"), "KeePassXC не видит Argon2: {info}");
        assert!(info.contains("Number of entries: 0"), "{info}");
    }
}

#[test]
fn vault_list_persists_between_restarts() {
    let dir = temp_dir("store");
    let store = dir.join("vaults.json");

    // Первый запуск: база добавлена, список записан на диск.
    let mut registry = Registry::default();
    registry.add(&fixture()).expect("add");
    passmanager_lib::store::save(&store, &registry.paths());

    // Перезапуск: список прочитан, база снова в списке и заблокирована.
    let mut restarted = Registry::default();
    for path in passmanager_lib::store::load(&store) {
        restarted.add(&path).expect("add");
    }
    let list = restarted.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "keepassxc31");
    assert!(list[0].locked, "после перезапуска база заблокирована");
    assert!(!list[0].dirty);

    // Удаление из списка тоже сохраняется.
    restarted.remove(&list[0].id).expect("remove");
    passmanager_lib::store::save(&store, &restarted.paths());
    assert!(passmanager_lib::store::load(&store).is_empty());
}

#[test]
fn kdbx40_requires_explicit_upgrade_before_save() {
    // Настоящий файл KDBX 4.0 нечем собрать в этом окружении (keepass пишет только 4.1,
    // keepassxc-cli создаёт 3.1), поэтому проверяется сама ветка апгрейда: база помечена
    // как 4.0, без явного согласия сохранение отклоняется, с согласием — пишется 4.1.
    let dir = temp_dir("upgrade");
    let path = dir.join("upgrade.kdbx");
    fs::copy(fixture(), &path).expect("copy");

    let mut registry = Registry::default();
    let info = registry.add(&path).expect("add");
    let mut opened = open_file(&path, PASSWORD).expect("open");
    opened.db.config.version = DatabaseVersion::KDB4(0);
    registry.install(&info.id, opened).expect("install");

    let snapshot = registry.snapshot(&info.id).expect("snapshot");
    assert!(snapshot.vault.needs_upgrade);

    let error = registry
        .prepare_save(&info.id, false)
        .err()
        .expect("должна быть ошибка");
    assert_eq!(error.code, "upgrade_required");

    let prepared = registry.prepare_save(&info.id, true).expect("save с апгрейдом");
    fs::write(&prepared.path, &prepared.data).expect("write");

    let mut reopened = Registry::default();
    let info = reopened.add(&path).expect("add");
    assert_eq!(info.format.as_deref(), Some("KDBX4.1"));
    assert!(info.can_save);
    assert!(!info.needs_upgrade);
}

#[test]
fn trash_is_not_a_destination_and_deleted_groups_restore_with_children() {
    let dir = temp_dir("restore-group");
    let (mut registry, source_id) = unlocked_registry(&fixture());
    let path = dir.join("trash.kdbx");
    let (prepared, vault) = registry.prepare_save_as(&source_id, &path).unwrap();
    fs::write(&path, prepared.data).unwrap();
    let id = vault.id.as_str();
    let snapshot = registry.snapshot(id).unwrap();
    let root = snapshot.root.id;
    let work = snapshot.root.children.iter().find(|g| g.name == "Work").unwrap();
    let input = EntryInput {
        title: "restore-fixture-8392".into(),
        ..Default::default()
    };
    let snapshot = registry.create_group(id, &work.id, "Nested").unwrap();
    let nested = &snapshot
        .root
        .children
        .iter()
        .find(|g| g.id == work.id)
        .unwrap()
        .children
        .iter()
        .find(|g| g.name == "Nested")
        .unwrap()
        .id;
    let child = registry.create_entry(id, nested, &input).unwrap();
    let other = registry
        .create_entry(
            id,
            &root,
            &EntryInput {
                title: "Keep".into(),
                ..Default::default()
            },
        )
        .unwrap();
    let bin = registry.delete_group(id, &work.id).unwrap().recycle_bin_id.unwrap();
    assert!(registry.entry_detail(id, &child.id).unwrap().in_recycle_bin);
    assert!(registry.search("restore-fixture-8392", 10).is_empty());
    for destination in [&bin, &work.id, nested] {
        assert!(registry.create_entry(id, destination, &input).is_err());
        assert!(registry.create_group(id, destination, "forbidden").is_err());
        assert!(registry.move_entry(id, &other.id, destination).is_err());
        assert!(
            registry
                .update_and_move(id, &other.id, &input, Some(destination))
                .is_err()
        );
        assert!(registry.restore_group(id, &work.id, destination).is_err());
    }
    assert_eq!(registry.entry_detail(id, &other.id).unwrap().title, "Keep");
    assert!(registry.delete_group(id, &bin).is_err());
    assert!(registry.restore_group(id, &bin, &root).is_err());
    registry.restore_group(id, &work.id, &root).unwrap();
    assert!(registry.restore_group(id, &work.id, &root).is_err());
    assert_eq!(registry.search("restore-fixture-8392", 10).len(), 1);
    registry.delete_entry(id, &child.id).unwrap();
    assert!(registry.move_entry(id, &child.id, &bin).is_err());
    registry.move_entry(id, &child.id, nested).unwrap();
    let saved = registry.prepare_save(id, false).unwrap();
    fs::write(&path, saved.data).unwrap();
    let (reopened, file) = unlocked_registry(&path);
    let restored = reopened.entry_detail(&file, &child.id).unwrap();
    assert_eq!(restored.group_id, *nested);
    assert!(!restored.in_recycle_bin);
    assert_eq!(restored.group_path, ["Work", "Nested"]);
}

#[test]
fn recycle_operations_survive_merging_with_an_unrelated_change() {
    use keepass::db::Times;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.kdbx");
    let (mut original, _) = passmanager_lib::vault::create_database("Merge test", PASSWORD).unwrap();
    let root = original.db.root().id();
    let work = original.db.root_mut().add_group().edit(|g| g.name = "Work".into()).id();
    let nested = original
        .db
        .group_mut(work)
        .unwrap()
        .add_group()
        .edit(|g| g.name = "Nested".into())
        .id();
    let entry = original.db.group_mut(nested).unwrap().add_entry().id();
    let independent = original.db.root_mut().add_entry().id();
    let bin = original
        .db
        .root_mut()
        .add_group()
        .edit(|g| g.name = "Recycle Bin".into())
        .id();
    original.db.meta.recyclebin_uuid = Some(bin.uuid());

    let old = Times::epoch();
    original.db.group_mut(work).unwrap().times.location_changed = Some(old);
    original.db.entry_mut(entry).unwrap().times.location_changed = Some(old);
    original.db.entry_mut(independent).unwrap().times.last_modification = Some(old);
    let mut bytes = Vec::new();
    original.db.save(&mut bytes, original.key.database_key()).unwrap();
    fs::write(&source, &bytes).unwrap();

    let (mut registry, id) = unlocked_registry(&source);
    let work_id = work.uuid().to_string();
    let root_id = root.uuid().to_string();
    registry.delete_group(&id, &work_id).unwrap();
    fs::write(&source, registry.prepare_save(&id, false).unwrap().data).unwrap();
    let moved = open_file(&source, PASSWORD).unwrap();
    let moved_group = moved.db.group(work).unwrap();
    assert_eq!(moved_group.parent().unwrap().id(), bin);
    assert!(moved_group.times.location_changed.unwrap() > old);
    original.db.merge(&moved.db).unwrap();
    assert_eq!(original.db.group(work).unwrap().parent().unwrap().id(), bin);

    // Снимок корзины имеет более раннюю метку перемещения. Это имитирует
    // сохранённую на другом устройстве ревизию и делает тест независимым от точности часов.
    let mut other = open_file(&source, PASSWORD).unwrap();
    other.db.group_mut(work).unwrap().times.location_changed = Some(old);
    let trash = dir.path().join("trash.kdbx");
    let mut bytes = Vec::new();
    other.db.save(&mut bytes, other.key.database_key()).unwrap();
    fs::write(&trash, &bytes).unwrap();

    // В независимой копии правят запись вне корзины.
    let concurrent = dir.path().join("concurrent.kdbx");
    {
        let mut unrelated = other.db.entry_mut(independent).unwrap();
        unrelated.set_unprotected("Title", "Независимая правка");
        unrelated.times.last_modification = Some(Times::now());
    }
    let mut bytes = Vec::new();
    other.db.save(&mut bytes, other.key.database_key()).unwrap();
    fs::write(&concurrent, &bytes).unwrap();

    let restore_path = dir.path().join("restore.kdbx");
    fs::copy(&trash, &restore_path).unwrap();
    let (mut restoring, restore_id) = unlocked_registry(&restore_path);
    restoring.restore_group(&restore_id, &work_id, &root_id).unwrap();
    fs::write(&restore_path, restoring.prepare_save(&restore_id, false).unwrap().data).unwrap();

    let restored = open_file(&restore_path, PASSWORD).unwrap();
    assert!(restored.db.group(work).unwrap().times.location_changed.unwrap() > old);
    let mut merged = open_file(&concurrent, PASSWORD).unwrap();
    merged.db.merge(&restored.db).unwrap();
    assert_eq!(merged.db.group(work).unwrap().parent().unwrap().id(), root);
    assert_eq!(merged.db.entry(entry).unwrap().parent().id(), nested);
    assert_eq!(
        merged.db.entry(independent).unwrap().get_title(),
        Some("Независимая правка")
    );

    // Удаление всей ветки не должно воскресить её из старой копии.
    let deleted = dir.path().join("deleted.kdbx");
    fs::copy(&trash, &deleted).unwrap();
    let (mut registry, id) = unlocked_registry(&deleted);
    registry.delete_group(&id, &work_id).unwrap();
    fs::write(&deleted, registry.prepare_save(&id, false).unwrap().data).unwrap();

    for reversed in [false, true] {
        let (left, right) = if reversed {
            (&concurrent, &deleted)
        } else {
            (&deleted, &concurrent)
        };
        let mut dest = open_file(left, PASSWORD).unwrap();
        let other = open_file(right, PASSWORD).unwrap();
        dest.db.merge(&other.db).unwrap();
        assert!(dest.db.group(work).is_none());
        assert!(dest.db.group(nested).is_none());
        assert!(dest.db.entry(entry).is_none());
        assert_eq!(
            dest.db.entry(independent).unwrap().get_title(),
            Some("Независимая правка")
        );
        for uuid in [work.uuid(), nested.uuid(), entry.uuid()] {
            assert!(dest.db.deleted_objects.contains_key(&uuid));
        }
    }

    // Обычная запись так же отслеживает перемещение и окончательное удаление.
    let single = dir.path().join("entry.kdbx");
    fs::copy(&trash, &single).unwrap();
    let (mut registry, id) = unlocked_registry(&single);
    registry.move_entry(&id, &entry.uuid().to_string(), &root_id).unwrap();
    let prepared = registry.prepare_save(&id, false).unwrap();
    fs::write(&single, prepared.data).unwrap();
    registry.mark_saved(&id, prepared.revision).unwrap();
    let reopened = open_file(&single, PASSWORD).unwrap();
    assert!(reopened.db.entry(entry).unwrap().times.location_changed.unwrap() > old);
    registry.delete_entry(&id, &entry.uuid().to_string()).unwrap();
    registry.delete_entry(&id, &entry.uuid().to_string()).unwrap();
    fs::write(&single, registry.prepare_save(&id, false).unwrap().data).unwrap();
    let reopened = open_file(&single, PASSWORD).unwrap();
    assert!(reopened.db.entry(entry).is_none());
    assert!(reopened.db.deleted_objects.contains_key(&entry.uuid()));
    assert!(reopened.db.group(bin).is_some());
}
