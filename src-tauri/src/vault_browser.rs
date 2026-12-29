//! Only fields of a live login with an exact HTTPS origin may leave the desktop.
//! The webview gets display labels and a request-scoped handle, never the secret.
use super::*;
use crate::browser::{Action, LoginPart};
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct Choice {
    pub(crate) id: String,
    #[serde(skip)]
    pub(crate) entry: EntryId,
    #[serde(skip)]
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) username: String,
    pub(crate) vault: String,
    group: String,
    path: String,
}

pub(crate) fn https_origin(value: &str) -> Option<String> {
    if value.len() > 8192
        || !value.get(..8)?.eq_ignore_ascii_case("https://")
        || value.contains(['\\', '\r', '\n', '\t'])
        || value.trim() != value
        || value[8..]
            .split(['/', '?', '#'])
            .next()
            .is_none_or(|authority| authority.is_empty() || authority.contains('@'))
    {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.origin().ascii_serialization())
}

fn matches(entry: &Entry, origin: &str, action: Action) -> bool {
    if is_expired(&entry.times)
        || resolved_kind(entry) != "login"
        || (entry.get_url().and_then(https_origin).as_deref() != Some(origin)
            && !entry_url_aliases(entry)
                .iter()
                .any(|url| https_alias_origin(url).as_deref() == Some(origin)))
    {
        return false;
    }
    match action {
        Action::Login | Action::Entries => {
            entry.get_password().is_some_and(|p| !p.is_empty())
                && entry.get_username().is_some_and(|u| !u.is_empty())
        }
        Action::Totp => entry_totp_uri(entry, None)
            .ok()
            .is_some_and(|uri| parse_totp(&uri).is_some()),
        Action::Create => true,
        Action::Vaults | Action::Check | Action::Forget | Action::Pair => false,
    }
}

// generation changes on edits, locking, switching keys and replacing the open database.
fn handle(request: Uuid, vault: &Vault, action: Action, entry: EntryId) -> String {
    sha256_hex(
        format!(
            "{request}:{action:?}:{}:{}:{}",
            vault.id,
            vault.generation,
            entry.uuid()
        )
        .as_bytes(),
    )
}

// Do not transmit file paths or stable cross-site identifiers to the extension.
fn vault_ref(origin: &str, vault: &Vault) -> String {
    sha256_hex(format!("browser-v1:{origin}\0{}", vault.id).as_bytes())
}

pub(crate) struct Fill {
    pub packet: Zeroizing<Vec<u8>>,
    pub vault: String,
    pub entry: EntryId,
}

pub(crate) struct GrantLabels {
    pub totp: bool,
    pub vault: String,
    pub title: String,
    pub username: String,
}

impl Registry {
    pub(crate) fn browser_vaults(&self, origin: &str) -> Vec<serde_json::Value> {
        self.vaults
            .iter()
            .map(|vault| {
                serde_json::json!({
                    "id": vault_ref(origin, vault),
                    "name": vault.name,
                    "locked": vault.open.is_none(),
                })
            })
            .collect()
    }

    pub(crate) fn browser_vault_open(&self, origin: &str, key: &str) -> bool {
        self.vaults.iter().any(|v| v.open.is_some() && vault_ref(origin, v) == key)
    }

    pub(crate) fn browser_vault_id(&self, origin: &str, key: &str) -> Option<String> {
        self.vaults
            .iter()
            .find(|v| vault_ref(origin, v) == key)
            .map(|v| v.id.clone())
    }

    pub(crate) fn browser_grant_labels(
        &self,
        request: Uuid,
        origin: &str,
        action: Action,
        entry: EntryId,
        choice: &str,
        key: &str,
    ) -> Option<GrantLabels> {
        let vault = self.vaults.iter().find(|v| vault_ref(origin, v) == key)?;
        if handle(request, vault, action, entry) != choice {
            return None;
        }
        let entry = active_entry(&vault.open.as_ref()?.db, entry).ok()?;
        matches(&entry, origin, action).then(|| GrantLabels {
            totp: action == Action::Entries && matches(&entry, origin, Action::Totp),
            vault: vault.display_name().to_owned(),
            title: searchable_text(&entry, fields::TITLE)
                .unwrap_or_default()
                .into(),
            username: searchable_text(&entry, fields::USERNAME)
                .unwrap_or_default()
                .into(),
        })
    }

    pub(crate) fn browser_choices(
        &self,
        request: Uuid,
        origin: &str,
        action: Action,
        only: Option<&str>,
    ) -> Vec<Choice> {
        let mut rows = vec![];
        for vault in &self.vaults {
            let Some(open) = &vault.open else { continue };
            if only.is_some_and(|key| key != vault_ref(origin, vault)) {
                continue;
            }
            let bin = recycle_bin_id(&open.db);
            for entry in open.db.iter_all_entries() {
                if in_recycle_bin(&open.db, entry.parent().id(), bin)
                    || !matches(&entry, origin, action)
                {
                    continue;
                }
                rows.push(Choice {
                    id: handle(request, vault, action, entry.id()),
                    entry: entry.id(),
                    key: vault_ref(origin, vault),
                    title: searchable_text(&entry, fields::TITLE)
                        .unwrap_or_default()
                        .into(),
                    username: searchable_text(&entry, fields::USERNAME)
                        .unwrap_or_default()
                        .into(),
                    vault: vault.display_name().into(),
                    group: group_path(&open.db, entry.parent().id()).join(" / "),
                    path: vault.path.to_string_lossy().into_owned(),
                });
            }
        }
        rows
    }

    #[cfg(test)]
    pub(crate) fn browser_fill(
        &self,
        request: Uuid,
        origin: &str,
        action: Action,
        choice: &str,
        only: Option<&str>,
    ) -> Option<Fill> {
        self.browser_fill_part(request, origin, action, choice, only, None, None)
    }

    pub(crate) fn browser_fill_part(
        &self,
        request: Uuid,
        origin: &str,
        action: Action,
        choice: &str,
        only: Option<&str>,
        part: Option<LoginPart>,
        session: Option<&str>,
    ) -> Option<Fill> {
        #[derive(Serialize)]
        struct Login<'a> {
            ok: bool,
            vault: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            username: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            password: Option<&'a str>,
            #[serde(rename = "fillSession", skip_serializing_if = "Option::is_none")]
            session: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct Otp<'a> {
            ok: bool,
            vault: &'a str,
            code: &'a str,
            #[serde(rename = "fillSession", skip_serializing_if = "Option::is_none")]
            session: Option<&'a str>,
        }

        for vault in &self.vaults {
            let Some(open) = &vault.open else { continue };
            if only.is_some_and(|key| key != vault_ref(origin, vault)) {
                continue;
            }
            let Some(candidate) = open
                .db
                .iter_all_entries()
                .find(|e| handle(request, vault, action, e.id()) == choice)
            else {
                continue;
            };
            let entry = active_entry(&open.db, candidate.id()).ok()?;
            if !matches(&entry, origin, action) {
                return None;
            }
            let mut output = Zeroizing::new(Vec::new());
            let key = vault_ref(origin, vault);
            match action {
                Action::Login => {
                    let login = Login {
                        ok: true,
                        vault: &key,
                        username: if part == Some(LoginPart::Password) {
                            None
                        } else {
                            entry.get_username()
                        },
                        password: if part == Some(LoginPart::Username) {
                            None
                        } else {
                            entry.get_password()
                        },
                        session,
                    };
                    serde_json::to_writer(&mut *output, &login).ok()?;
                }
                Action::Totp => {
                    let uri = Zeroizing::new(entry_totp_uri(&entry, None).ok()?);
                    let code = Zeroizing::new(totp_code_from_uri(&uri).ok()?.code);
                    serde_json::to_writer(
                        &mut *output,
                        &Otp {
                            ok: true,
                            vault: &key,
                            code: &code,
                            session,
                        },
                    )
                    .ok()?;
                }
                Action::Vaults
                | Action::Check
                | Action::Entries
                | Action::Create
                | Action::Forget
                | Action::Pair => return None,
            }
            return Some(Fill {
                packet: output,
                vault: key,
                entry: entry.id(),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE: &str = "https://example.test";

    #[test]
    fn exact_origin_includes_scheme_host_and_port() {
        for url in ["https://EXAMPLE.test:443/account?ok", SITE] {
            assert_eq!(https_origin(url).as_deref(), Some(SITE));
        }
        for url in [
            "http://example.test",
            "https://example.test:444",
            "https://sub.example.test",
            "https://example.test.evil.test",
            "https://example.test@evil.test",
            "https://evil.test@example.test",
            "https://example.test\\@evil.test",
            "https:///example.test",
            "https://example.test.",
            "example.test",
            "file:///example.test",
        ] {
            assert_ne!(https_origin(url).as_deref(), Some(SITE));
        }
    }

    #[test]
    fn login_and_totp_match_only_the_primary_or_an_explicit_alias_origin() {
        let mut db = Database::with_config(new_database_config());
        let mut root = db.root_mut();
        let mut entry = root.add_entry();
        apply_entry(
            &mut entry,
            &EntryInput {
                kind: Some("login".into()),
                url: format!("{SITE}/login"),
                url_aliases: Some(vec![
                    "https://auth.example.test:8443/idp?hint=account".into(),
                    "https://other.test/account".into(),
                ]),
                username: "user".into(),
                password: "example".into(),
                totp: Some("JBSWY3DPEHPK3PXP".into()),
                ..Default::default()
            },
        )
        .unwrap();

        for action in [Action::Login, Action::Totp] {
            for origin in [SITE, "https://auth.example.test:8443", "https://other.test"] {
                assert!(matches(&entry, origin, action), "{origin}");
            }
            for origin in [
                "http://auth.example.test:8443",
                "https://auth.example.test",
                "https://sub.auth.example.test:8443",
                "https://auth.example.test.evil.test:8443",
                "https://other.test.",
            ] {
                assert!(!matches(&entry, origin, action), "{origin}");
            }
        }

        set_entry_kind(&mut entry, Some("server"));
        assert!(!matches(&entry, "https://other.test", Action::Login));
        set_entry_kind(&mut entry, Some("login"));
        entry.times.expires = Some(true);
        entry.times.expiry = Times::now() - Duration::seconds(1);
        assert!(!matches(&entry, "https://other.test", Action::Login));
    }

    #[test]
    fn only_selected_live_login_fields_leave_the_vault() {
        for digits in [6, 8] {
            let mut registry = Registry::default();
            let mut db = Database::with_config(new_database_config());
            db.meta.recyclebin_enabled = Some(true);
            let mut id = None;
            for kind in ["login", "server", "crypto", "note", "card"] {
                let mut root = db.root_mut();
                let mut entry = root.add_entry();
                set_entry_kind(&mut entry, Some(kind));
                entry.set_unprotected(fields::URL, "https://example.test/login");
                entry.set_unprotected(fields::USERNAME, "demo");
                entry.set_protected(fields::PASSWORD, "example-password");
                entry.set_protected(
                    fields::OTP,
                    format!("otpauth://totp/demo?secret=JBSWY3DPEHPK3PXP&digits={digits}"),
                );
                entry.set_protected("Other", "never-export");
                if kind == "login" {
                    id = Some(entry.id());
                }
            }
            let vault = registry
                .install_new(
                    "a.kdbx".into(),
                    OpenVault {
                        db,
                        key: VaultKey::new("example"),
                        source_hash: String::new(),
                    },
                )
                .unwrap()
                .id;
            let req = Uuid::new_v4();
            let rows = registry.browser_choices(req, SITE, Action::Login, None);
            assert_eq!(rows.len(), 1);
            assert!(
                !serde_json::to_string(&rows)
                    .unwrap()
                    .contains("example-password")
            );
            let selected = &rows[0].id;
            let read = |r: &Registry, request, origin, action| {
                r.browser_fill(request, origin, action, selected, None)
            };
            assert!(read(&registry, Uuid::new_v4(), SITE, Action::Login).is_none());
            assert!(read(&registry, req, "https://other.test", Action::Login).is_none());
            let reply = read(&registry, req, SITE, Action::Login).unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&reply.packet).unwrap(),
                serde_json::json!({"ok":true,"vault":vault_ref(SITE,&registry.vaults[0]),"username":"demo","password":"example-password"})
            );
            assert!(read(&registry, req, SITE, Action::Totp).is_none());
            let otp = registry.browser_choices(req, SITE, Action::Totp, None);
            let code = registry
                .browser_fill(req, SITE, Action::Totp, &otp[0].id, None)
                .unwrap();
            let result: serde_json::Value = serde_json::from_slice(&code.packet).unwrap();
            assert_eq!(result.as_object().unwrap().len(), 3);
            assert_eq!(result["code"].as_str().unwrap().len(), digits);
            registry.get_mut(&vault).unwrap().touch();
            assert!(read(&registry, req, SITE, Action::Login).is_none());
            registry
                .delete_entry(&vault, &id.unwrap().uuid().to_string())
                .unwrap();
            assert!(
                registry
                    .browser_choices(req, SITE, Action::Login, None)
                    .is_empty()
            );
            registry.lock(&vault).unwrap();
            assert!(read(&registry, req, SITE, Action::Login).is_none());
        }
    }
    #[test]
    fn copied_vaults_have_distinct_choices_even_for_identical_entry_ids() {
        let mut registry = Registry::default();
        let mut db = Database::with_config(new_database_config());
        {
            let mut root = db.root_mut();
            let mut entry = root.add_entry();
            entry.set_unprotected(fields::URL, SITE);
            entry.set_unprotected(fields::USERNAME, "demo");
            entry.set_protected(fields::PASSWORD, "example");
        }
        let open = OpenVault {
            db,
            key: VaultKey::new("example"),
            source_hash: String::new(),
        };
        registry.install_new("a.kdbx".into(), open.clone()).unwrap();
        registry.install_new("b.kdbx".into(), open).unwrap();
        // Exercise the vault identity check independently of the generation nonce.
        registry.vaults[1].generation = registry.vaults[0].generation;
        let req = Uuid::new_v4();
        let rows = registry.browser_choices(req, SITE, Action::Login, None);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].id, rows[1].id);
        let key = vault_ref(SITE, &registry.vaults[1]);
        let selected = registry.browser_choices(req, SITE, Action::Login, Some(&key));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, rows[1].id);
        assert!(
            registry
                .browser_fill(req, SITE, Action::Login, &rows[0].id, Some(&key))
                .is_none()
        );
        registry.lock(&rows[1].path).unwrap();
        assert!(
            registry
                .browser_choices(req, SITE, Action::Login, Some(&key))
                .is_empty()
        );
        assert!(
            registry
                .browser_fill(req, SITE, Action::Login, &rows[1].id, None)
                .is_none()
        );
        assert!(
            registry
                .browser_fill(req, SITE, Action::Login, &rows[0].id, None)
                .is_some()
        );
    }
}
