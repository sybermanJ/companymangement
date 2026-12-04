//! External collaboration short links, access logs, and strictly whitelisted
//! external views.
//!
//! Global routing (`share_route`) maps a short code to a `tenant_id` without
//! exposing any business data. Once inside a `TenantTx`, every query runs under
//! PostgreSQL row-level security. External writes attribute the existing
//! internal user column to `share.created_by` (accountable owner) while tagging
//! `share_link_id` and `external_actor` for audit and contribution filtering.

use crate::flow::{item_specs, notify, SpecRow};
use crate::work::{event_external, get_item, get_project, AttachmentRow};
use crate::{map_unique, Result, StoreError, TenantTx};
use chrono::{DateTime, NaiveDate, Utc};
use cm_domain::share::{ShareScope, TargetKind, SPREAD_ALERT_IP_THRESHOLD};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// Resolve a short code to its tenant before opening a tenant-scoped transaction.
pub async fn route_tenant(pool: &PgPool, code: &str) -> Result<Option<Uuid>> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT tenant_id FROM share_route WHERE code = $1")
        .bind(code)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.0))
}

pub struct NewShare<'a> {
    pub code: &'a str,
    pub target_kind: TargetKind,
    pub target_id: Uuid,
    pub auth_mode: &'a str,
    pub pin_hash: Option<&'a str>,
    pub scope: ShareScope,
    pub title: &'a str,
    pub external_note: &'a str,
    pub max_files: i32,
    pub max_bytes: i64,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ShareRow {
    pub id: Uuid,
    pub code: String,
    pub target_kind: String,
    pub target_id: Uuid,
    pub target_label: String,
    pub auth_mode: String,
    pub scope: String,
    pub title: String,
    pub external_note: String,
    pub max_files: i32,
    pub max_bytes: i64,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub access_count: i64,
    pub last_access_at: Option<DateTime<Utc>>,
    pub uploaded_files: i64,
    pub uploaded_bytes: i64,
    pub created_by: Uuid,
    pub created_by_name: String,
    pub created_at: DateTime<Utc>,
}

const SHARE_SELECT: &str = "
    SELECT s.id, s.code, s.target_kind, s.target_id,
           CASE
               WHEN s.target_kind = 'project' THEN COALESCE((SELECT p.key || ' · ' || p.name FROM project p WHERE p.id = s.target_id), '')
               ELSE COALESCE((SELECT COALESCE(w.key || ' · ', '') || w.title FROM work_item w WHERE w.id = s.target_id), '')
           END AS target_label,
           s.auth_mode, s.scope, s.title, s.external_note, s.max_files, s.max_bytes,
           s.expires_at, s.revoked_at, s.access_count, s.last_access_at,
           (SELECT count(*) FROM attachment a WHERE a.share_link_id = s.id) AS uploaded_files,
           COALESCE((SELECT sum(a.size_bytes) FROM attachment a WHERE a.share_link_id = s.id), 0)::bigint AS uploaded_bytes,
           s.created_by, u.display_name AS created_by_name, s.created_at
    FROM share_link s JOIN app_user u ON u.id = s.created_by";

/// Internal full record used by public handlers to verify access, PIN and quotas.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ShareRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub code: String,
    pub target_kind: String,
    pub target_id: Uuid,
    pub auth_mode: String,
    pub pin_hash: Option<String>,
    pub scope: String,
    pub title: String,
    pub external_note: String,
    pub max_files: i32,
    pub max_bytes: i64,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub spread_alerted: bool,
    pub created_by: Uuid,
    pub creator_active: bool,
    pub uploaded_files: i64,
    pub uploaded_bytes: i64,
}

pub async fn create_share(t: &mut TenantTx, actor: Uuid, n: NewShare<'_>) -> Result<ShareRow> {
    // Verify target belongs to this tenant before inserting.
    match n.target_kind {
        TargetKind::Project => {
            get_project(t, n.target_id).await?;
        }
        TargetKind::WorkItem => {
            get_item(t, n.target_id).await?;
        }
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO share_link (id, tenant_id, code, target_kind, target_id, auth_mode, pin_hash,
                                 scope, title, external_note, max_files, max_bytes, expires_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id)
    .bind(t.tenant_id)
    .bind(n.code)
    .bind(n.target_kind.as_str())
    .bind(n.target_id)
    .bind(n.auth_mode)
    .bind(n.pin_hash)
    .bind(n.scope.as_str())
    .bind(n.title)
    .bind(n.external_note)
    .bind(n.max_files)
    .bind(n.max_bytes)
    .bind(n.expires_at)
    .bind(actor)
    .execute(&mut *t.tx)
    .await
    .map_err(|e| map_unique(e, "share code"))?;

    sqlx::query("INSERT INTO share_route (code, tenant_id) VALUES ($1, $2)")
        .bind(n.code)
        .bind(t.tenant_id)
        .execute(&mut *t.tx)
        .await
        .map_err(|e| map_unique(e, "share code"))?;

    get_share(t, id).await
}

pub async fn get_share(t: &mut TenantTx, id: Uuid) -> Result<ShareRow> {
    sqlx::query_as::<_, ShareRow>(&format!("{SHARE_SELECT} WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(&mut *t.tx)
        .await?
        .ok_or(StoreError::NotFound)
}

pub async fn list_shares(
    t: &mut TenantTx,
    target_kind: Option<&str>,
    target_id: Option<Uuid>,
    creator_only: Option<Uuid>,
) -> Result<Vec<ShareRow>> {
    Ok(sqlx::query_as::<_, ShareRow>(&format!(
        "{SHARE_SELECT}
         WHERE ($1::text IS NULL OR s.target_kind = $1)
           AND ($2::uuid IS NULL OR s.target_id = $2)
           AND ($3::uuid IS NULL OR s.created_by = $3)
         ORDER BY s.revoked_at IS NOT NULL, s.created_at DESC
         LIMIT 200"
    ))
    .bind(target_kind)
    .bind(target_id)
    .bind(creator_only)
    .fetch_all(&mut *t.tx)
    .await?)
}

pub async fn revoke_share(t: &mut TenantTx, actor: Uuid, id: Uuid) -> Result<ShareRow> {
    let r = sqlx::query(
        "UPDATE share_link SET revoked_at = COALESCE(revoked_at, now()), revoked_by = COALESCE(revoked_by, $2)
         WHERE id = $1",
    )
    .bind(id)
    .bind(actor)
    .execute(&mut *t.tx)
    .await?;
    if r.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    get_share(t, id).await
}

/// Revoke all active share links created by a member (e.g. when deactivated).
pub async fn revoke_by_creator(t: &mut TenantTx, actor: Uuid, creator: Uuid) -> Result<u64> {
    let r = sqlx::query(
        "UPDATE share_link SET revoked_at = now(), revoked_by = $2
         WHERE created_by = $1 AND revoked_at IS NULL",
    )
    .bind(creator)
    .bind(actor)
    .execute(&mut *t.tx)
    .await?;
    Ok(r.rows_affected())
}

pub async fn get_record_by_code(t: &mut TenantTx, code: &str) -> Result<ShareRecord> {
    sqlx::query_as::<_, ShareRecord>(
        "SELECT s.id, s.tenant_id, tn.name AS tenant_name, s.code, s.target_kind, s.target_id,
                s.auth_mode, s.pin_hash, s.scope, s.title, s.external_note, s.max_files, s.max_bytes,
                s.expires_at, s.revoked_at, s.spread_alerted, s.created_by,
                EXISTS (
                    SELECT 1 FROM membership m
                    WHERE m.tenant_id = s.tenant_id AND m.user_id = s.created_by AND m.status = 'active'
                ) AS creator_active,
                (SELECT count(*) FROM attachment a WHERE a.share_link_id = s.id) AS uploaded_files,
                COALESCE((SELECT sum(a.size_bytes) FROM attachment a WHERE a.share_link_id = s.id), 0)::bigint AS uploaded_bytes
         FROM share_link s
         JOIN tenant tn ON tn.id = s.tenant_id
         WHERE s.code = $1",
    )
    .bind(code)
    .fetch_optional(&mut *t.tx)
    .await?
    .ok_or(StoreError::NotFound)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AccessLogRow {
    pub id: Uuid,
    pub action: String,
    pub external_actor: String,
    pub ip: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

pub async fn list_access_logs(t: &mut TenantTx, share_id: Uuid) -> Result<Vec<AccessLogRow>> {
    get_share(t, share_id).await?;
    Ok(sqlx::query_as::<_, AccessLogRow>(
        "SELECT id, action, external_actor, ip, detail, created_at
         FROM share_access_log
         WHERE share_link_id = $1
         ORDER BY created_at DESC
         LIMIT 100",
    )
    .bind(share_id)
    .fetch_all(&mut *t.tx)
    .await?)
}

pub async fn record_access(
    t: &mut TenantTx,
    share: &ShareRecord,
    action: &str,
    external_actor: &str,
    ip: &str,
    detail: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO share_access_log (id, tenant_id, share_link_id, action, external_actor, ip, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::now_v7())
    .bind(t.tenant_id)
    .bind(share.id)
    .bind(action)
    .bind(external_actor)
    .bind(ip)
    .bind(detail)
    .execute(&mut *t.tx)
    .await?;

    if action == "view" {
        sqlx::query(
            "UPDATE share_link SET access_count = access_count + 1, last_access_at = now() WHERE id = $1",
        )
        .bind(share.id)
        .execute(&mut *t.tx)
        .await?;

        // Warn link creator once if a link is accessed from unusually many distinct IPs in 24h.
        if !share.spread_alerted && !ip.is_empty() {
            let (ips,): (i64,) = sqlx::query_as(
                "SELECT count(DISTINCT ip) FROM share_access_log
                 WHERE share_link_id = $1 AND ip <> '' AND created_at > now() - interval '24 hours'",
            )
            .bind(share.id)
            .fetch_one(&mut *t.tx)
            .await?;
            if ips >= SPREAD_ALERT_IP_THRESHOLD {
                sqlx::query("UPDATE share_link SET spread_alerted = true WHERE id = $1")
                    .bind(share.id)
                    .execute(&mut *t.tx)
                    .await?;
                notify(
                    t,
                    share.created_by,
                    "share_spread",
                    &format!("外部短链访问异常扩散：{}", share.code),
                    &format!(
                        "短链 {} 在 24 小时内已被 {} 个不同 IP 访问，如非预期请及时吊销。",
                        share.code, ips
                    ),
                    "/org",
                )
                .await?;
            }
        }
    }
    Ok(())
}

// ---------- strictly whitelisted public views ----------

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PublicPlanItem {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub kind: String,
    pub key: Option<String>,
    pub title: String,
    pub status: String,
    pub planned_start: Option<NaiveDate>,
    pub planned_end: Option<NaiveDate>,
    pub progress_pct: i16,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicProjectView {
    pub key: String,
    pub name: String,
    pub status: String,
    pub planned_start: Option<NaiveDate>,
    pub planned_end: Option<NaiveDate>,
    pub items: Vec<PublicPlanItem>,
}

/// Sanitized project timeline for external viewers: zero budgets, costs, hours,
/// internal notes, or member emails.
pub async fn public_project_view(t: &mut TenantTx, project_id: Uuid) -> Result<PublicProjectView> {
    let p = get_project(t, project_id).await?;
    let items = sqlx::query_as::<_, PublicPlanItem>(
        "SELECT id, parent_id, kind, key, title, status, planned_start, planned_end, progress_pct, sort_order
         FROM work_item
         WHERE project_id = $1 AND kind IN ('phase', 'task', 'milestone')
         ORDER BY sort_order, created_at",
    )
    .bind(project_id)
    .fetch_all(&mut *t.tx)
    .await?;
    Ok(PublicProjectView {
        key: p.key,
        name: p.name,
        status: p.status,
        planned_start: p.planned_start,
        planned_end: p.planned_end,
        items,
    })
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PublicAttachment {
    pub id: Uuid,
    pub kind: String,
    pub file_name: String,
    pub size_bytes: i64,
    pub from_external: bool,
    pub external_actor: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PublicSubmission {
    pub id: Uuid,
    pub spec_id: Uuid,
    pub attachment_id: Option<Uuid>,
    pub value: String,
    pub from_external: bool,
    pub external_actor: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PublicEvent {
    pub id: Uuid,
    pub kind: String,
    pub external_actor: String,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicItemView {
    pub key: Option<String>,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub is_open: bool,
    pub planned_start: Option<NaiveDate>,
    pub planned_end: Option<NaiveDate>,
    pub progress_pct: i16,
    pub specs: Vec<SpecRow>,
    pub attachments: Vec<PublicAttachment>,
    pub submissions: Vec<PublicSubmission>,
    pub events: Vec<PublicEvent>,
}

/// Sanitized single work-item view: only explicitly shared attachments or files
/// uploaded through this link are shown; internal work logs, descriptions,
/// hand-offs, and budgets are never exposed.
pub async fn public_item_view(
    t: &mut TenantTx,
    share_id: Uuid,
    item_id: Uuid,
) -> Result<PublicItemView> {
    let it = get_item(t, item_id).await?;
    let is_open = !matches!(it.status.as_str(), "done" | "cancelled");
    let specs = item_specs(t, &it).await?;
    let attachments = sqlx::query_as::<_, PublicAttachment>(
        "SELECT id, kind, file_name, size_bytes,
                (share_link_id IS NOT NULL) AS from_external,
                external_actor, created_at
         FROM attachment
         WHERE work_item_id = $1 AND (external_visible = true OR share_link_id = $2)
         ORDER BY created_at",
    )
    .bind(item_id)
    .bind(share_id)
    .fetch_all(&mut *t.tx)
    .await?;

    let submissions = sqlx::query_as::<_, PublicSubmission>(
        "SELECT d.id, d.spec_id, d.attachment_id, d.value,
                (d.share_link_id IS NOT NULL) AS from_external,
                d.external_actor, d.created_at
         FROM deliverable_submission d
         LEFT JOIN attachment a ON a.id = d.attachment_id
         WHERE d.work_item_id = $1
           AND (d.share_link_id = $2 OR (d.attachment_id IS NOT NULL AND a.external_visible = true))
         ORDER BY d.created_at",
    )
    .bind(item_id)
    .bind(share_id)
    .fetch_all(&mut *t.tx)
    .await?;

    let events = sqlx::query_as::<_, PublicEvent>(
        "SELECT id, kind, external_actor, payload, created_at
         FROM work_item_event
         WHERE work_item_id = $1 AND share_link_id = $2
         ORDER BY created_at DESC
         LIMIT 50",
    )
    .bind(item_id)
    .bind(share_id)
    .fetch_all(&mut *t.tx)
    .await?;

    Ok(PublicItemView {
        key: it.key,
        title: it.title,
        kind: it.kind,
        status: it.status,
        is_open,
        planned_start: it.planned_start,
        planned_end: it.planned_end,
        progress_pct: it.progress_pct,
        specs,
        attachments,
        submissions,
        events,
    })
}

/// Strictly verify an attachment belongs to the shared work item and is allowed
/// to be downloaded through this share link.
pub async fn get_external_attachment(
    t: &mut TenantTx,
    share_id: Uuid,
    item_id: Uuid,
    att_id: Uuid,
) -> Result<AttachmentRow> {
    sqlx::query_as::<_, AttachmentRow>(
        "SELECT id, work_item_id, work_log_id, kind, file_name, mime, size_bytes, sha256,
                object_key, uploaded_by, external_visible, share_link_id, external_actor, created_at
         FROM attachment
         WHERE id = $1 AND work_item_id = $2 AND (external_visible = true OR share_link_id = $3)",
    )
    .bind(att_id)
    .bind(item_id)
    .bind(share_id)
    .fetch_optional(&mut *t.tx)
    .await?
    .ok_or(StoreError::NotFound)
}

// ---------- external writes (Scheme B: accountable creator + external provenance) ----------

#[allow(clippy::too_many_arguments)]
pub async fn external_create_attachment(
    t: &mut TenantTx,
    share: &ShareRecord,
    external_actor: &str,
    id: Uuid,
    kind: &str,
    file_name: &str,
    mime: &str,
    size_bytes: i64,
    sha256: &str,
    object_key: &str,
) -> Result<PublicAttachment> {
    let it = get_item(t, share.target_id).await?;
    sqlx::query(
        "INSERT INTO attachment (id, tenant_id, work_item_id, kind, file_name, mime, size_bytes,
                                 sha256, object_key, uploaded_by, external_visible, share_link_id, external_actor)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, $11, $12)",
    )
    .bind(id)
    .bind(t.tenant_id)
    .bind(it.id)
    .bind(kind)
    .bind(file_name)
    .bind(mime)
    .bind(size_bytes)
    .bind(sha256)
    .bind(object_key)
    .bind(share.created_by)
    .bind(share.id)
    .bind(external_actor)
    .execute(&mut *t.tx)
    .await?;

    event_external(
        t,
        it.id,
        share.created_by,
        share.id,
        external_actor,
        "external_attachment_added",
        json!({ "name": file_name, "kind": kind, "code": share.code }),
    )
    .await?;

    sqlx::query_as::<_, PublicAttachment>(
        "SELECT id, kind, file_name, size_bytes, true AS from_external, external_actor, created_at
         FROM attachment WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *t.tx)
    .await
    .map_err(Into::into)
}

pub async fn external_submit_deliverable(
    t: &mut TenantTx,
    share: &ShareRecord,
    external_actor: &str,
    spec_id: Uuid,
    value: &str,
    attachment_id: Option<Uuid>,
) -> Result<Uuid> {
    let it = get_item(t, share.target_id).await?;
    let specs = item_specs(t, &it).await?;
    let s = specs
        .iter()
        .find(|s| s.id == spec_id)
        .ok_or(StoreError::NotFound)?;

    let media = matches!(s.kind.as_str(), "image" | "audio" | "video" | "file");
    if media {
        let a = get_external_attachment(
            t,
            share.id,
            it.id,
            attachment_id.ok_or(StoreError::Invalid("a file is required"))?,
        )
        .await?;
        if s.kind != "file" && a.kind != s.kind {
            return Err(StoreError::Invalid(
                "the file type does not match this deliverable",
            ));
        }
    } else {
        let v = value.trim();
        if v.is_empty() {
            return Err(StoreError::Invalid("a value is required"));
        }
        if s.kind == "link" && !(v.starts_with("https://") || v.starts_with("http://")) {
            return Err(StoreError::Invalid(
                "a link must start with http:// or https://",
            ));
        }
        if s.kind == "git_commit" && !(7..=64).contains(&v.len()) && !v.contains("/commit/") {
            return Err(StoreError::Invalid("give a commit SHA or commit URL"));
        }
    }

    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO deliverable_submission
            (id, tenant_id, spec_id, work_item_id, attachment_id, value, submitted_by, share_link_id, external_actor)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(t.tenant_id)
    .bind(spec_id)
    .bind(it.id)
    .bind(attachment_id)
    .bind(value.trim())
    .bind(share.created_by)
    .bind(share.id)
    .bind(external_actor)
    .execute(&mut *t.tx)
    .await?;

    event_external(
        t,
        it.id,
        share.created_by,
        share.id,
        external_actor,
        "external_deliverable_submitted",
        json!({ "kind": s.kind, "code": share.code }),
    )
    .await?;

    Ok(id)
}

pub async fn external_comment(
    t: &mut TenantTx,
    share: &ShareRecord,
    external_actor: &str,
    note: &str,
) -> Result<()> {
    let it = get_item(t, share.target_id).await?;
    event_external(
        t,
        it.id,
        share.created_by,
        share.id,
        external_actor,
        "external_comment",
        json!({ "note": note, "code": share.code }),
    )
    .await
}

pub async fn external_accept(
    t: &mut TenantTx,
    share: &ShareRecord,
    external_actor: &str,
    decision: &str,
    note: &str,
) -> Result<()> {
    let it = get_item(t, share.target_id).await?;
    event_external(
        t,
        it.id,
        share.created_by,
        share.id,
        external_actor,
        "external_acceptance",
        json!({ "decision": decision, "note": note, "code": share.code }),
    )
    .await
}

/// Notify internal owners (link creator, item holder, project PM) of external activity.
pub async fn notify_external_activity(
    t: &mut TenantTx,
    share: &ShareRecord,
    subject: &str,
    body: &str,
) -> Result<()> {
    let it = get_item(t, share.target_id).await?;
    let mut recipients = vec![share.created_by];
    if let Some(h) = it.holder_user_id {
        if !recipients.contains(&h) {
            recipients.push(h);
        }
    }
    let link = if let Some(pid) = it.project_id {
        let p = get_project(t, pid).await?;
        if !recipients.contains(&p.owner_id) {
            recipients.push(p.owner_id);
        }
        format!("/projects/{pid}?item={}", it.id)
    } else {
        "/my".into()
    };
    for u in recipients {
        notify(t, u, "external_collab", subject, body, &link).await?;
    }
    Ok(())
}
