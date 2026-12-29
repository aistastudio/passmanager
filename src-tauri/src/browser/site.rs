//! Site metadata is an independent, opt-in permission. Never send local paths,
//! groups, KDBX identifiers, or a future match the user has not reviewed.
use super::*;
use crate::vault::Registry;
use serde_json::json;

// The vault reference is already origin-scoped. The preference is stable
// across KDBX edits, but cannot be used as a fill or metadata grant.
fn preference(vault: &str, entry: keepass::db::EntryId) -> String {
    crate::sync::sha256_hex(format!("browser-favorite-v1:{vault}:{}", entry.uuid()).as_bytes())
}

impl Request {
    pub(super) fn accepts(&self, entry: keepass::db::EntryId) -> bool {
        self.favorite.as_ref().is_none_or(|expected| {
            self.vault
                .as_deref()
                .is_some_and(|vault| preference(vault, entry) == *expected)
        })
    }
}

impl Access {
    pub(super) fn site_entries(
        &self,
        req: &Request,
        registry: &Registry,
    ) -> Vec<serde_json::Value> {
        let Some(origin) = req.origin.as_deref() else {
            return vec![];
        };
        self.grants.iter().filter(|grant| {
            grant.action == Action::Entries
                && grant.session == req.session
                && grant.origin == origin
                && req.vault.as_deref().is_none_or(|key| key == grant.vault)
        }).filter_map(|grant| {
            let labels = registry.browser_grant_labels(
                grant.request, origin, grant.action, grant.entry, &grant.handle, &grant.vault,
            )?;
            Some(json!({
                "id": grant.handle,
                "vault": grant.vault,
                "title": labels.title,
                "username": labels.username,
                "favorite": preference(&grant.vault, grant.entry),
                "totp": labels.totp,
            }))
        }).collect()
    }

    pub(super) fn selected_entry(
        &self,
        req: &Request,
        registry: &Registry,
    ) -> Option<keepass::db::EntryId> {
        let origin = req.origin.as_deref()?;
        let key = req.vault.as_deref()?;
        let id = req.entry.as_deref()?;
        self.grants
            .iter()
            .find(|g| {
                g.action == Action::Entries
                    && g.handle == id
                    && g.vault == key
                    && g.session == req.session
                    && g.origin == origin
                    && registry
                        .browser_grant_labels(g.request, origin, g.action, g.entry, &g.handle, key)
                        .is_some()
            })
            .map(|g| g.entry)
    }

    pub(super) fn allow_entries(
        &mut self,
        req: &Request,
        request: Uuid,
        registry: &Registry,
        ids: Vec<String>,
    ) -> Packet {
        let Some(origin) = req.origin.as_deref() else {
            return failure("denied");
        };
        let choices =
            registry.browser_choices(request, origin, Action::Entries, req.vault.as_deref());
        // An empty search is disclosed only after the user confirms it
        // in desktop, never as part of the automatic vault listing.
        if ids.is_empty() && choices.is_empty() {
            return Zeroizing::new(br#"{"ok":true,"empty":true}"#.to_vec());
        }
        if ids.is_empty()
            || ids.len() > 100
            || ids.len() != choices.iter().filter(|c| ids.contains(&c.id)).count()
        {
            return failure("denied");
        }
        self.grants.retain(|g| {
            g.action != Action::Entries || g.session != req.session || g.origin != origin
        });
        for choice in choices.into_iter().filter(|c| ids.contains(&c.id)) {
            if self.grants.len() >= 256 {
                self.grants.remove(0);
            }
            self.grants.push(Grant {
                part: None,
                id: Uuid::new_v4(),
                request,
                session: req.session.clone(),
                origin: origin.to_owned(),
                action: Action::Entries,
                entry: choice.entry,
                handle: choice.id,
                vault: choice.key,
            });
        }
        Zeroizing::new(br#"{"ok":true}"#.to_vec())
    }

    pub(super) fn created(
        req: &Request,
        request: Uuid,
        registry: &Registry,
        id: Uuid,
        marker: &str,
    ) -> Packet {
        let (Some(origin), Some(key)) = (req.origin.as_deref(), req.vault.as_deref()) else {
            return failure("denied");
        };
        let action = if req.fill_after_create {
            Action::Login
        } else {
            Action::Create
        };
        let choices = registry.browser_choices(request, origin, action, Some(key));
        let Some(choice) = choices.iter().find(|c| c.entry.uuid() == id) else {
            return failure("denied");
        };
        if !req.fill_after_create {
            return Zeroizing::new(br#"{"ok":true,"created":true}"#.to_vec());
        }
        registry
            .browser_fill_part(
                request,
                origin,
                Action::Login,
                &choice.id,
                Some(key),
                None,
                Some(marker),
            )
            .map(|f| f.packet)
            .unwrap_or_else(|| failure("denied"))
    }
}
