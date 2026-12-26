//! Local credential checks. The report DTO carries only vault/entry/access IDs and flags.
use std::collections::HashMap;

use chrono::{Days, Duration, Local, NaiveDate, NaiveDateTime};
use keepass::db::{Entry, Times, fields};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{
    Registry, access_ids, account_field, entry_totp_uri, expiry_matches, in_recycle_bin,
    parse_totp, recycle_bin_id, resolved_kind,
};
use crate::dto::{ExpiryFilter, PasswordIssue};

const STALE_DAYS: i64 = 365;
const ROTATION_LOOKAHEAD: Days = Days::new(30);
const TOTP_REQUIRED_TAG: &str = "2fa-required";

struct Finding<'a> {
    issue: PasswordIssue,
    password: Option<&'a str>,
    ssh_key: Option<[u8; 32]>,
}

impl PasswordIssue {
    fn any(&self) -> bool {
        self.weak
            || self.reused
            || self.expired
            || self.stale
            || self.rotation_overdue
            || self.rotation_upcoming
            || self.ssh_key_reused
            || self.missing_totp
    }
}

impl Registry {
    pub fn password_report(&self) -> Vec<PasswordIssue> {
        let now = Times::now();
        let today = Local::now().date_naive();
        let cutoff = now - Duration::days(STALE_DAYS);
        let mut entries = Vec::new();
        for vault in &self.vaults {
            let Some(open) = &vault.open else { continue };
            let bin = recycle_bin_id(&open.db);
            for entry in open.db.iter_all_entries() {
                if !in_recycle_bin(&open.db, entry.parent().id(), bin) {
                    entries.push((vault, entry));
                }
            }
        }

        let mut findings = Vec::new();
        let mut passwords = HashMap::new();
        let mut ssh_keys = HashMap::new();
        for (vault, entry) in &entries {
            let entry_id = entry.id().uuid().to_string();
            let expired = expiry_matches(&entry.times, ExpiryFilter::Expired, now);
            let totp_required = entry
                .tags
                .iter()
                .any(|tag| tag.trim().eq_ignore_ascii_case(TOTP_REQUIRED_TAG));
            let access_ids = if resolved_kind(entry) == "server" {
                access_ids(entry).into_iter().map(Some).collect()
            } else {
                vec![None]
            };
            let first_finding = findings.len();
            for id in access_ids {
                let password =
                    account_field(entry, id, fields::PASSWORD).filter(|value| !value.is_empty());
                let username = account_field(entry, id, fields::USERNAME);
                let ssh_key = id
                    .and_then(|id| entry.get(&format!("Passmanager.Access.{id}.PrivateKey")))
                    .and_then(ssh_key_fingerprint);
                let rotation = id
                    .and_then(|id| entry.get(&format!("Passmanager.Access.{id}.RotateAt")))
                    .and_then(|date| NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").ok());
                // The host model always supplies access 1, including for entries with only secondary accounts.
                if id.is_some()
                    && password.is_none()
                    && ssh_key.is_none()
                    && rotation.is_none()
                    && username.is_none_or(|value| value.trim().is_empty())
                {
                    continue;
                }
                if let Some(password) = password {
                    *passwords.entry(password).or_insert(0usize) += 1;
                }
                if let Some(key) = ssh_key {
                    *ssh_keys.entry(key).or_insert(0usize) += 1;
                }
                let missing_totp = totp_required && !has_usable_totp(entry, id);
                findings.push(Finding {
                    password,
                    ssh_key,
                    issue: PasswordIssue {
                        vault_id: vault.id.clone(),
                        entry_id: entry_id.clone(),
                        access_id: id.map(str::to_owned),
                        weak: password.is_some_and(weak),
                        reused: false,
                        expired,
                        stale: password.is_some_and(|password| stale(entry, id, password, cutoff)),
                        rotation_overdue: rotation.is_some_and(|date| date <= today),
                        rotation_upcoming: rotation
                            .is_some_and(|date| date > today && date <= today + ROTATION_LOOKAHEAD),
                        ssh_key_reused: false,
                        missing_totp,
                    },
                });
            }
            // Legacy or empty host entries can still have a KDBX entry expiry.
            if expired && findings.len() == first_finding {
                findings.push(Finding {
                    password: None,
                    ssh_key: None,
                    issue: PasswordIssue {
                        vault_id: vault.id.clone(),
                        entry_id,
                        access_id: None,
                        expired: true,
                        weak: false,
                        reused: false,
                        stale: false,
                        rotation_overdue: false,
                        rotation_upcoming: false,
                        ssh_key_reused: false,
                        missing_totp: false,
                    },
                });
            }
        }

        findings
            .into_iter()
            .filter_map(
                |Finding {
                     mut issue,
                     password,
                     ssh_key,
                 }| {
                    issue.reused = password.is_some_and(|password| passwords[password] > 1);
                    issue.ssh_key_reused = ssh_key.is_some_and(|key| ssh_keys[&key] > 1);
                    issue.any().then_some(issue)
                },
            )
            .collect()
    }
}

fn weak(password: &str) -> bool {
    if password.chars().count() < 12 {
        return true;
    }
    let bytes = password.as_bytes();
    if (1..=8).any(|len| {
        bytes.len().is_multiple_of(len)
            && bytes.len() > len
            && bytes
                .chunks_exact(len)
                .all(|part| part.eq_ignore_ascii_case(&bytes[..len]))
    }) {
        return true;
    }
    let lower = Zeroizing::new(password.trim().to_lowercase());
    const SEQUENCES: &[&str] = &[
        "012345678901234567890123456789",
        "987654321098765432109876543210",
        "abcdefghijklmnopqrstuvwxyz",
        "zyxwvutsrqponmlkjihgfedcba",
        "qwertyuiopasdfghjklzxcvbnm",
    ];
    if SEQUENCES
        .iter()
        .any(|sequence| sequence.contains(lower.as_str()))
    {
        return true;
    }
    const COMMON: &[&str] = &[
        "password",
        "passw0rd",
        "qwerty",
        "qwertyuiop",
        "letmein",
        "welcome",
        "iloveyou",
        "admin",
        "пароль",
        "йцукен",
        "йцукенгшщз",
        "123456",
        "abcdefghijklmnopqrstuvwxyz",
    ];
    COMMON.iter().any(|pattern| {
        let mut rest = lower.as_str();
        while let Some(tail) = rest.strip_prefix(pattern) {
            rest = tail;
        }
        rest.len() != lower.len()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte.is_ascii_punctuation())
    })
}

fn stale(entry: &Entry, access: Option<&str>, password: &str, cutoff: NaiveDateTime) -> bool {
    let Some(modified) = entry.times.last_modification else {
        return false;
    };
    let history = entry
        .history
        .as_ref()
        .map(|history| history.get_entries().as_slice())
        .unwrap_or_default();
    let username = account_field(entry, access, fields::USERNAME);
    let mut latest_matching_before_cutoff = None;
    let mut latest_different = None;

    for old in history {
        let same = account_field(old, access, fields::PASSWORD) == Some(password)
            && account_field(old, access, fields::USERNAME) == username;
        let Some(time) = old.times.last_modification else {
            // An undated password change makes it impossible to establish an unchanged interval.
            if !same {
                return false;
            }
            continue;
        };
        if time > modified {
            return false;
        }
        if same && time <= cutoff {
            latest_matching_before_cutoff = latest_matching_before_cutoff.max(Some(time));
        } else if !same {
            latest_different = latest_different.max(Some(time));
        }
    }

    if modified <= cutoff && (entry.times.creation == Some(modified) || latest_different.is_some())
    {
        latest_matching_before_cutoff = Some(modified);
    }
    latest_matching_before_cutoff > latest_different
}

fn ssh_key_fingerprint(key: &str) -> Option<[u8; 32]> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    // Compare stored key material without retaining a second copy of the key.
    let mut digest = Sha256::new();
    if key.starts_with("-----BEGIN ") {
        // PEM/Base64 key material may have different line breaks after export or paste.
        for bytes in key.as_bytes().split(|byte| byte.is_ascii_whitespace()) {
            digest.update(bytes);
        }
    } else {
        for line in key.lines().map(str::trim).filter(|line| !line.is_empty()) {
            digest.update(line.as_bytes());
            digest.update(b"\n");
        }
    }
    Some(digest.finalize().into())
}

fn has_usable_totp(entry: &Entry, access: Option<&str>) -> bool {
    entry_totp_uri(entry, access)
        .ok()
        .map(Zeroizing::new)
        .is_some_and(|uri| parse_totp(&uri).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keepass::db::{Database, History};

    fn new_entry() -> Entry {
        let mut db = Database::new();
        let id = db.root_mut().add_entry().id();
        (*db.entry(id).unwrap()).clone()
    }

    #[test]
    fn predictable_passwords_include_long_repeats_and_common_words_with_suffixes() {
        for password in [
            "short",
            "abababababab",
            "passW0rd2026!?",
            "123456123456",
            "zyxwvutsrqpo",
            "йцукенгшщз123",
        ] {
            assert!(weak(password));
        }
        assert!(!weak("Ad8$r2YYr!n7V"));
    }

    #[test]
    fn history_tracks_the_password_in_each_account_and_stops_at_changes() {
        let now = Times::now();
        let cutoff = now - Duration::days(STALE_DAYS);
        let mut entry = new_entry();
        entry.times.last_modification = Some(now);
        entry.set_protected(fields::PASSWORD, "first-current");
        entry.set_protected("Passmanager.Access.2.Password", "second-current");
        let mut first = entry.clone();
        first.times.last_modification = Some(cutoff - Duration::days(1));
        let mut later = entry.clone();
        later.times.last_modification = Some(now - Duration::days(3));
        later.set_protected("Passmanager.Access.2.Password", "second-intervening");
        let history = entry.history.get_or_insert_with(History::default);
        history.add_entry(first);
        history.add_entry(later);
        assert!(stale(&entry, Some("1"), "first-current", cutoff));
        assert!(!stale(&entry, Some("2"), "second-current", cutoff));
    }

    #[test]
    fn an_old_edit_without_history_is_not_a_known_password_change_date() {
        let cutoff = Times::now() - Duration::days(STALE_DAYS);
        let fixed = cutoff - Duration::days(1);
        let mut entry = new_entry();
        entry.times.last_modification = Some(fixed);
        entry.set_protected(fields::PASSWORD, "current-password");
        assert!(!stale(&entry, None, "current-password", cutoff));
        entry.times.creation = Some(fixed);
        assert!(stale(&entry, None, "current-password", cutoff));
    }
}
