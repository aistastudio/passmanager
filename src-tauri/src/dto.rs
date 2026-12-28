use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultInfo {
    pub id: String,
    pub path: String,
    pub name: String,
    pub locked: bool,
    pub dirty: bool,
    pub volatile_draft: bool,
    pub uses_key_file: Option<bool>,
    pub format: Option<String>,
    /// Можно ли сохранять изменения в этот файл.
    pub can_save: bool,
    /// Для сохранения базу нужно обновить до KDBX 4.1.
    pub needs_upgrade: bool,
    pub missing: bool,
    pub entry_count: Option<usize>,
    pub group_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupDto {
    pub id: String,
    pub name: String,
    pub notes: Option<String>,
    pub is_recycle_bin: bool,
    /// Количество записей в группе и всех её подгруппах.
    pub entry_count: usize,
    pub children: Vec<GroupDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntrySummary {
    pub id: String,
    /// Тип записи: login, server, card, address, crypto, note.
    pub kind: Option<String>,
    pub group_id: String,
    pub group_path: Vec<String>,
    pub title: String,
    pub username: String,
    pub url: String,
    pub tags: Vec<String>,
    pub has_totp: bool,
    pub has_password: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_count: Option<usize>,
    pub attachment_count: usize,
    pub modified: Option<i64>,
    pub expired: bool,
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSnapshot {
    pub vault: VaultInfo,
    pub root: GroupDto,
    pub entries: Vec<EntrySummary>,
    pub recycle_bin_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor_draft: Option<String>,
    pub editor_session: uuid::Uuid,
    pub recovery_conflict: bool,
    pub recycle_bin_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomField {
    pub key: String,
    pub value: String,
    pub protected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInfo {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub index: usize,
    pub modified: Option<i64>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDetail {
    pub id: String,
    /// Тип записи (login, server, card, address, crypto, note), если он сохранён.
    pub kind: Option<String>,
    pub group_id: String,
    pub group_path: Vec<String>,
    pub in_recycle_bin: bool,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub url_aliases: Vec<String>,
    pub notes: String,
    /// Сырое значение TOTP (otpauth://-ссылка).
    pub totp: Option<String>,
    pub tags: Vec<String>,
    pub custom_fields: Vec<CustomField>,
    pub attachments: Vec<AttachmentInfo>,
    pub created: Option<i64>,
    pub modified: Option<i64>,
    pub expires_at: Option<i64>,
    pub expired: bool,
    pub favorite: bool,
    pub history: Vec<HistoryItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFieldInput {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub protected: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryInput {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub url: String,
    /// Omit to keep existing aliases, or pass an empty list to remove them.
    #[serde(default)]
    pub url_aliases: Option<Vec<String>>,
    #[serde(default)]
    pub notes: String,
    /// Тип записи: login, server, card, address, crypto, note.
    #[serde(default)]
    pub kind: Option<String>,
    /// otpauth://-ссылка или голый Base32-секрет.
    #[serde(default)]
    pub totp: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub custom_fields: Vec<CustomFieldInput>,
    /// Отсутствие значения сохраняет срок, null отключает его.
    #[serde(default, deserialize_with = "deserialize_expiry")]
    pub expires_at: Option<Option<i64>>,
}

fn deserialize_expiry<'de, D>(deserializer: D) -> Result<Option<Option<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<i64>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpCode {
    pub code: String,
    pub remaining: u64,
    pub period: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub vault_id: String,
    pub vault_name: String,
    pub entry: EntrySummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<SearchAccess>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchAccess {
    pub id: String,
    pub username: String,
    pub protocol: String,
    pub port: String,
    pub address: String,
    pub role: String,
    pub environment: String,
    pub has_totp: bool,
    pub has_password: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordIssue {
    pub vault_id: String,
    pub entry_id: String,
    pub access_id: Option<String>,
    pub weak: bool,
    pub reused: bool,
    pub expired: bool,
    pub stale: bool,
    pub rotation_overdue: bool,
    pub rotation_upcoming: bool,
    pub ssh_key_reused: bool,
    pub missing_totp: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CopyField {
    Username,
    Password,
    Totp,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilters {
    pub vault_id: Option<String>,
    pub kind: Option<String>,
    pub tag: Option<String>,
    pub protocol: Option<String>,
    pub expiry: Option<ExpiryFilter>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExpiryFilter {
    Expired,
    Soon,
    Valid,
    None,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordOptions {
    pub length: usize,
    #[serde(default = "default_true")]
    pub uppercase: bool,
    #[serde(default = "default_true")]
    pub lowercase: bool,
    #[serde(default = "default_true")]
    pub digits: bool,
    #[serde(default = "default_true")]
    pub symbols: bool,
    #[serde(default)]
    pub exclude_ambiguous: bool,
}
