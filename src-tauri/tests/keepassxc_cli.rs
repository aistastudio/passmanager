//! Exercise an actual second writer. Run explicitly in CI so a missing CLI
//! cannot turn a compatibility check into a successful no-op.
use passmanager_lib::{
    dto::{CustomFieldInput, EntryInput},
    fsutil,
    vault::{Registry, open_file},
};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn cli(args: &[&str]) -> String {
    let binary = std::env::var_os("KEEPASSXC_CLI_OVERRIDE").unwrap_or_else(|| {
        let mac = Path::new("/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli");
        if mac.exists() {
            mac.as_os_str().to_owned()
        } else {
            "keepassxc-cli".into()
        }
    });
    let mut child = Command::new(binary)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("install KeePassXC or set KEEPASSXC_CLI_OVERRIDE");
    child.stdin.take().unwrap().write_all(b"test\n").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "KeePassXC {}: {}",
        args[0],
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn open(path: &Path) -> (Registry, String) {
    let mut registry = Registry::default();
    let id = registry.add(path).unwrap().id;
    registry.install(&id, open_file(path, "test").unwrap()).unwrap();
    (registry, id)
}

#[test]
#[ignore = "requires keepassxc-cli"]
fn keepassxc_and_passmanager_edit_the_same_kdbx41_without_losing_data() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("База 0.7.kdbx");
    let file = path.to_str().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");
    let (mut original, id) = open(&fixture);
    let entry = original
        .snapshot(&id)
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.title == "GitHub")
        .unwrap();
    let input = EntryInput {
        title: entry.title,
        username: "deploy".into(),
        password: "example-only".into(),
        notes: "First writer".into(),
        totp: Some("JBSWY3DPEHPK3PXP".into()),
        custom_fields: vec![CustomFieldInput {
            key: "PIN".into(),
            value: "4242".into(),
            protected: true,
        }],
        ..Default::default()
    };
    original.update_entry(&id, &entry.id, &input).unwrap();
    let (copy, _) = original.prepare_save_as(&id, &path).unwrap();
    fsutil::write_new(&path, &copy.data).unwrap();
    let (mut stale, stale_id) = open(&path);
    let save = stale.prepare_save(&stale_id, false).unwrap();
    let before = stale.entry_detail(&stale_id, &entry.id).unwrap();
    assert_eq!(
        cli(&["show", "-q", "-a", "Password", file, "Work/GitHub"]).trim(),
        "example-only"
    );
    cli(&[
        "edit",
        "-q",
        "-u",
        "ops",
        "--notes",
        "Смена дежурства",
        file,
        "Work/GitHub",
    ]);
    let after_external = std::fs::read(&path).unwrap();
    let old_hash = stale.source_hash(&stale_id).unwrap().unwrap().to_owned();
    assert_eq!(
        stale.prepare_save(&stale_id, false).err().unwrap().code,
        "external_change"
    );
    assert_eq!(
        fsutil::replace_vault_checked(&path, &save.data, &old_hash, 3)
            .unwrap_err()
            .code,
        "external_change"
    );
    assert_eq!(std::fs::read(&path).unwrap(), after_external);

    let (mut pm, id) = open(&path);
    let detail = pm.entry_detail(&id, &entry.id).unwrap();
    assert_eq!(detail.username, "ops");
    assert_eq!(detail.notes, "Смена дежурства");
    assert_eq!(detail.password, before.password);
    assert_eq!(detail.totp, before.totp);
    assert!(detail.history.len() > before.history.len());
    assert!(
        detail
            .custom_fields
            .iter()
            .any(|f| f.key == "PIN" && f.value == "4242" && f.protected)
    );
    assert_eq!(
        pm.attachment_data(&id, &entry.id, "hello.txt").unwrap(),
        b"Hello, attachments!\n"
    );
    pm.create_entry(
        &id,
        &entry.group_id,
        &EntryInput {
            title: "Second entry".into(),
            username: "admin".into(),
            ..Default::default()
        },
    )
    .unwrap();
    // KeePassXC can choose KDBX 4.0 when the file uses no 4.1-only features.
    // The desktop flow requires a separate upgrade confirmation in that case.
    let upgrade = pm.snapshot(&id).unwrap().vault.needs_upgrade;
    if upgrade {
        assert_eq!(pm.prepare_save(&id, false).err().unwrap().code, "upgrade_required");
        assert_eq!(std::fs::read(&path).unwrap(), after_external);
    }
    let final_save = pm.prepare_save(&id, upgrade).unwrap();
    fsutil::replace_vault_checked(&path, &final_save.data, pm.source_hash(&id).unwrap().unwrap(), 3).unwrap();
    assert_eq!(
        cli(&["show", "-q", "-a", "Notes", file, "Work/GitHub"]).trim(),
        "Смена дежурства"
    );
    assert_eq!(
        cli(&["show", "-q", "-a", "UserName", file, "Work/Second entry"]).trim(),
        "admin"
    );
    let exported = temp.path().join("hello.txt");
    cli(&[
        "attachment-export",
        "-q",
        file,
        "Work/GitHub",
        "hello.txt",
        exported.to_str().unwrap(),
    ]);
    assert_eq!(std::fs::read(exported).unwrap(), b"Hello, attachments!\n");
}
