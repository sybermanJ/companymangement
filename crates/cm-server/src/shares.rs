//! External collaboration short links: internal management endpoints and
//! strictly scoped public endpoints.

use crate::auth::{hash_password, token_hash, verify_password, SESSION_COOKIE};
use crate::storage::StorageError;
use crate::work::{begin, can_manage, clean_name, kind_for, manage_item, serve_file_forced};
use crate::{ApiError, AppState, Session};
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use chrono::{Duration, Utc};
use cm_domain::share::{
    self as ds, AccessDecision, AuthMode, ShareAction, ShareError, ShareScope, TargetKind,
    CODE_LEN, DEFAULT_MAX_BYTES, DEFAULT_MAX_FILES, EXTERNAL_MAX_FILE_BYTES,
};
use cm_store::shares::{self as st, NewShare, ShareRecord};
use cm_store::{StoreError, TenantTx};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use sha2::Sha256;
use uuid::Uuid;

/// Response headers attached to every public share response to prevent search
/// engine indexing, referrer leakage of short codes, and MIME sniffing.
pub async fn external_headers(req: axum::extract::Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

fn map_share_err(e: ShareError) -> ApiError {
    match e {
        ShareError::Revoked | ShareError::CreatorInactive => {
            ApiError::new(StatusCode::GONE, "share_revoked", e.to_string())
        }
        ShareError::Expired => ApiError::new(StatusCode::GONE, "share_expired", e.to_string()),
        ShareError::TargetClosed => {
            ApiError::new(StatusCode::CONFLICT, "target_closed", e.to_string())
        }
        ShareError::ActionNotAllowed => {
            ApiError::new(StatusCode::FORBIDDEN, "forbidden", e.to_string())
        }
        ShareError::QuotaExceeded => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "quota_exceeded",
            e.to_string(),
        ),
        ShareError::UnsafeFileType => {
            ApiError::new(StatusCode::BAD_REQUEST, "unsafe_file", e.to_string())
        }
        ShareError::InvalidScopeForTarget | ShareError::InvalidPin => {
            ApiError::bad_request(e.to_string())
        }
    }
}

fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
        .map(str::trim)
        .unwrap_or("")
        .chars()
        .take(64)
        .collect()
}

fn pin_cookie_name(code: &str) -> String {
    format!("cm_share_{code}")
}

fn pin_cookie_value(rec: &ShareRecord) -> Option<String> {
    let key = rec.pin_hash.as_deref()?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).ok()?;
    mac.update(format!("{}:{}:{}", rec.tenant_id, rec.id, rec.code).as_bytes());
    Some(
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn pin_verified(jar: &CookieJar, rec: &ShareRecord) -> bool {
    let Some(expected) = pin_cookie_value(rec) else {
        return false;
    };
    jar.get(&pin_cookie_name(&rec.code))
        .is_some_and(|c| constant_eq(c.value().as_bytes(), expected.as_bytes()))
}

async fn session_matches_tenant(
    s: &AppState,
    jar: &CookieJar,
    tenant_id: Uuid,
) -> Result<bool, ApiError> {
    let Some(tok) = jar.get(SESSION_COOKIE).map(|c| c.value().to_owned()) else {
        return Ok(false);
    };
    Ok(cm_store::session_lookup(&s.pool, &token_hash(&tok))
        .await?
        .is_some_and(|(_, t)| t == tenant_id))
}

async fn can_manage_target(
    t: &mut TenantTx,
    c: &crate::work::Caller,
    kind: TargetKind,
    target_id: Uuid,
) -> Result<bool, ApiError> {
    if c.is_admin {
        return Ok(true);
    }
    match kind {
        TargetKind::Project => {
            let p = cm_store::work::get_project(t, target_id).await?;
            Ok(can_manage(c, &p))
        }
        TargetKind::WorkItem => {
            let it = cm_store::work::get_item(t, target_id).await?;
            Ok(it.holder_user_id == Some(c.user) || manage_item(t, c, &it).await?)
        }
    }
}

fn generate_code() -> String {
    let mut raw = [0u8; CODE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    ds::encode_code(&raw)
}

// ---------- internal endpoints ----------

#[derive(Deserialize)]
pub struct ListQuery {
    target_kind: Option<String>,
    target_id: Option<Uuid>,
}

pub async fn list_shares(
    State(s): State<AppState>,
    session: Session,
    Query(q): Query<ListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let (mut t, c) = begin(&s, &session).await?;
    let rows = match (q.target_kind.as_deref(), q.target_id) {
        (Some(k), Some(id)) => {
            let kind = TargetKind::parse(k)
                .ok_or_else(|| ApiError::bad_request("target_kind must be project or work_item"))?;
            if !can_manage_target(&mut t, &c, kind, id).await? {
                return Err(ApiError::forbidden());
            }
            st::list_shares(&mut t, Some(kind.as_str()), Some(id), None).await?
        }
        (None, None) => {
            let creator_only = if c.is_admin { None } else { Some(c.user) };
            st::list_shares(&mut t, None, None, creator_only).await?
        }
        _ => {
            return Err(ApiError::bad_request(
                "provide both target_kind and target_id",
            ))
        }
    };
    t.commit().await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct CreateShareBody {
    target_kind: String,
    target_id: Uuid,
    #[serde(default = "default_auth_mode")]
    auth_mode: String,
    pin: Option<String>,
    #[serde(default = "default_scope")]
    scope: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    external_note: String,
    #[serde(default = "default_expires_days")]
    expires_in_days: i64,
    max_files: Option<i32>,
    max_bytes: Option<i64>,
}
fn default_auth_mode() -> String {
    "none".into()
}
fn default_scope() -> String {
    "read".into()
}
fn default_expires_days() -> i64 {
    7
}

pub async fn create_share(
    State(s): State<AppState>,
    session: Session,
    Json(b): Json<CreateShareBody>,
) -> Result<impl IntoResponse, ApiError> {
    let target_kind = TargetKind::parse(&b.target_kind)
        .ok_or_else(|| ApiError::bad_request("target_kind must be project or work_item"))?;
    let auth_mode = AuthMode::parse(&b.auth_mode)
        .ok_or_else(|| ApiError::bad_request("auth_mode must be none, pin or login"))?;
    let scope = ShareScope::parse(&b.scope)
        .ok_or_else(|| ApiError::bad_request("scope must be read, deliver or accept"))?;
    ds::validate_config(target_kind, auth_mode, scope, b.pin.as_deref()).map_err(map_share_err)?;
    if !(1..=365).contains(&b.expires_in_days) {
        return Err(ApiError::bad_request("expires_in_days must be 1–365"));
    }
    if b.title.chars().count() > 200 || b.external_note.chars().count() > 4000 {
        return Err(ApiError::bad_request("title or external_note is too long"));
    }
    let max_files = b.max_files.unwrap_or(DEFAULT_MAX_FILES);
    let max_bytes = b.max_bytes.unwrap_or(DEFAULT_MAX_BYTES);
    if !(0..=200).contains(&max_files) || !(0..=2 * 1024 * 1024 * 1024).contains(&max_bytes) {
        return Err(ApiError::bad_request("upload quota out of range"));
    }
    let pin_hash = match auth_mode {
        AuthMode::Pin => Some(hash_password(b.pin.as_deref().unwrap_or("").trim())?),
        _ => None,
    };

    let (mut t, c) = begin(&s, &session).await?;
    if !can_manage_target(&mut t, &c, target_kind, b.target_id).await? {
        return Err(ApiError::forbidden());
    }
    let expires_at = Utc::now() + Duration::days(b.expires_in_days);
    let mut created = None;
    for _ in 0..3 {
        let code = generate_code();
        match st::create_share(
            &mut t,
            c.user,
            NewShare {
                code: &code,
                target_kind,
                target_id: b.target_id,
                auth_mode: auth_mode.as_str(),
                pin_hash: pin_hash.as_deref(),
                scope,
                title: b.title.trim(),
                external_note: b.external_note.trim(),
                max_files,
                max_bytes,
                expires_at,
            },
        )
        .await
        {
            Ok(row) => {
                created = Some(row);
                break;
            }
            Err(StoreError::Conflict(_)) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    let row = created.ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "could not allocate share code",
        )
    })?;
    cm_store::finance::audit(
        &mut t,
        c.user,
        "share.create",
        json!({
            "id": row.id,
            "code": row.code,
            "target_kind": row.target_kind,
            "target_id": row.target_id,
            "auth_mode": row.auth_mode,
            "scope": row.scope,
        }),
    )
    .await?;
    t.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

pub async fn revoke_share(
    State(s): State<AppState>,
    session: Session,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let (mut t, c) = begin(&s, &session).await?;
    let existing = st::get_share(&mut t, id).await?;
    let kind = TargetKind::parse(&existing.target_kind).ok_or(StoreError::NotFound)?;
    if existing.created_by != c.user
        && !can_manage_target(&mut t, &c, kind, existing.target_id).await?
    {
        return Err(ApiError::forbidden());
    }
    let row = st::revoke_share(&mut t, c.user, id).await?;
    cm_store::finance::audit(
        &mut t,
        c.user,
        "share.revoke",
        json!({ "id": row.id, "code": row.code }),
    )
    .await?;
    t.commit().await?;
    Ok(Json(row))
}

pub async fn list_logs(
    State(s): State<AppState>,
    session: Session,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let (mut t, c) = begin(&s, &session).await?;
    let existing = st::get_share(&mut t, id).await?;
    let kind = TargetKind::parse(&existing.target_kind).ok_or(StoreError::NotFound)?;
    if existing.created_by != c.user
        && !can_manage_target(&mut t, &c, kind, existing.target_id).await?
    {
        return Err(ApiError::forbidden());
    }
    let logs = st::list_access_logs(&mut t, id).await?;
    t.commit().await?;
    Ok(Json(logs))
}

#[derive(Deserialize)]
pub struct ExternalVisibleBody {
    visible: bool,
}

pub async fn set_attachment_external(
    State(s): State<AppState>,
    session: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<ExternalVisibleBody>,
) -> Result<impl IntoResponse, ApiError> {
    let (mut t, c) = begin(&s, &session).await?;
    let att = cm_store::work::get_attachment(&mut t, id).await?;
    if !can_manage_target(&mut t, &c, TargetKind::WorkItem, att.work_item_id).await? {
        return Err(ApiError::forbidden());
    }
    let updated = cm_store::work::set_attachment_external_visible(&mut t, id, b.visible).await?;
    t.commit().await?;
    Ok(Json(updated))
}

// ---------- public short-link endpoints ----------

async fn resolve_share(
    s: &AppState,
    code: &str,
) -> Result<(TenantTx, ShareRecord, AuthMode, ShareScope, TargetKind), ApiError> {
    if !ds::valid_code(code) {
        return Err(ApiError::from(StoreError::NotFound));
    }
    let tenant = st::route_tenant(&s.pool, code)
        .await?
        .ok_or_else(|| ApiError::from(StoreError::NotFound))?;
    let mut t = TenantTx::begin(&s.pool, tenant, None).await?;
    let rec = st::get_record_by_code(&mut t, code).await?;
    let auth_mode = AuthMode::parse(&rec.auth_mode).ok_or(StoreError::NotFound)?;
    let scope = ShareScope::parse(&rec.scope).ok_or(StoreError::NotFound)?;
    let target_kind = TargetKind::parse(&rec.target_kind).ok_or(StoreError::NotFound)?;
    Ok((t, rec, auth_mode, scope, target_kind))
}

async fn authorize_public(
    s: &AppState,
    jar: &CookieJar,
    rec: &ShareRecord,
    auth_mode: AuthMode,
) -> Result<AccessDecision, ApiError> {
    let expired = rec.expires_at <= Utc::now();
    let logged_in = if auth_mode == AuthMode::Login {
        session_matches_tenant(s, jar, rec.tenant_id).await?
    } else {
        false
    };
    let pin_ok = if auth_mode == AuthMode::Pin {
        pin_verified(jar, rec)
    } else {
        false
    };
    ds::check_access(
        rec.revoked_at.is_some(),
        expired,
        rec.creator_active,
        auth_mode,
        logged_in,
        pin_ok,
    )
    .map_err(map_share_err)
}

fn require_allowed(dec: AccessDecision) -> Result<(), ApiError> {
    match dec {
        AccessDecision::Allow => Ok(()),
        AccessDecision::NeedPin => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "pin_required",
            "PIN verification required",
        )),
        AccessDecision::NeedLogin => Err(ApiError::unauthorized()),
    }
}

pub async fn public_get(
    State(s): State<AppState>,
    Path(code): Path<String>,
    jar: CookieJar,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let (mut t, rec, auth_mode, _scope, target_kind) = resolve_share(&s, &code).await?;
    let dec = authorize_public(&s, &jar, &rec, auth_mode).await?;
    let meta = json!({
        "code": rec.code,
        "tenant_name": rec.tenant_name,
        "target_kind": rec.target_kind,
        "auth_mode": rec.auth_mode,
        "scope": rec.scope,
        "title": rec.title,
        "external_note": rec.external_note,
        "expires_at": rec.expires_at,
        "max_files": rec.max_files,
        "max_bytes": rec.max_bytes,
        "uploaded_files": rec.uploaded_files,
        "uploaded_bytes": rec.uploaded_bytes,
    });
    match dec {
        AccessDecision::NeedPin => {
            t.commit().await?;
            return Ok(Json(json!({
                "status": "pin_required",
                "share": {
                    "code": rec.code,
                    "tenant_name": rec.tenant_name,
                    "target_kind": rec.target_kind,
                    "auth_mode": rec.auth_mode,
                    "scope": rec.scope,
                    "title": rec.title,
                    "expires_at": rec.expires_at,
                }
            })));
        }
        AccessDecision::NeedLogin => {
            t.commit().await?;
            return Ok(Json(json!({
                "status": "login_required",
                "share": {
                    "code": rec.code,
                    "tenant_name": rec.tenant_name,
                    "target_kind": rec.target_kind,
                    "auth_mode": rec.auth_mode,
                    "scope": rec.scope,
                    "title": rec.title,
                    "expires_at": rec.expires_at,
                }
            })));
        }
        AccessDecision::Allow => {}
    }

    let ip = client_ip(&headers);
    st::record_access(&mut t, &rec, "view", "", &ip, "").await?;
    let body = match target_kind {
        TargetKind::Project => {
            let project = st::public_project_view(&mut t, rec.target_id).await?;
            json!({ "status": "ok", "share": meta, "project": project })
        }
        TargetKind::WorkItem => {
            let item = st::public_item_view(&mut t, rec.id, rec.target_id).await?;
            json!({ "status": "ok", "share": meta, "item": item })
        }
    };
    t.commit().await?;
    Ok(Json(body))
}

#[derive(Deserialize)]
pub struct UnlockBody {
    pin: String,
}

pub async fn public_unlock(
    State(s): State<AppState>,
    Path(code): Path<String>,
    jar: CookieJar,
    headers: HeaderMap,
    Json(b): Json<UnlockBody>,
) -> Result<impl IntoResponse, ApiError> {
    let ip = client_ip(&headers);
    let limit_key = format!("share:{code}:{ip}");
    if s.share_limiter.is_blocked(&limit_key) {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_attempts",
            "too many failed attempts; try again in 15 minutes",
        ));
    }
    let (mut t, rec, auth_mode, _, _) = resolve_share(&s, &code).await?;
    let expired = rec.expires_at <= Utc::now();
    // Validate link lifecycle (revoked / expired / inactive creator) before checking PIN.
    let _ = ds::check_access(
        rec.revoked_at.is_some(),
        expired,
        rec.creator_active,
        auth_mode,
        false,
        false,
    )
    .map_err(map_share_err)?;
    if auth_mode != AuthMode::Pin {
        t.commit().await?;
        return Ok((jar, StatusCode::NO_CONTENT));
    }
    let ok = rec
        .pin_hash
        .as_deref()
        .is_some_and(|h| verify_password(b.pin.trim(), h));
    if !ok {
        s.share_limiter.record_failure(&limit_key);
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "bad_pin",
            "wrong access PIN",
        ));
    }
    s.share_limiter.clear(&limit_key);
    st::record_access(&mut t, &rec, "unlock", "", &ip, "").await?;
    t.commit().await?;

    let val = pin_cookie_value(&rec).ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "could not issue access cookie",
        )
    })?;
    let ttl_secs = (rec.expires_at - Utc::now())
        .num_seconds()
        .clamp(60, 7 * 24 * 3600);
    let cookie = Cookie::build((pin_cookie_name(&rec.code), val))
        .http_only(true)
        .secure(s.cookie_secure)
        .same_site(SameSite::Lax)
        .path(format!("/api/v1/public/shares/{}", rec.code))
        .max_age(time::Duration::seconds(ttl_secs))
        .build();
    Ok((jar.add(cookie), StatusCode::NO_CONTENT))
}

fn validate_actor_name(raw: &str) -> Result<String, ApiError> {
    let n = raw.trim();
    let len = n.chars().count();
    if !(1..=80).contains(&len) {
        return Err(ApiError::bad_request("your name is required (1–80 chars)"));
    }
    Ok(n.to_owned())
}

#[derive(Deserialize)]
pub struct ExternalDeliverBody {
    external_actor: String,
    spec_id: Option<Uuid>,
    #[serde(default)]
    value: String,
    #[serde(default)]
    note: String,
}

pub async fn public_deliver(
    State(s): State<AppState>,
    Path(code): Path<String>,
    jar: CookieJar,
    headers: HeaderMap,
    Json(b): Json<ExternalDeliverBody>,
) -> Result<impl IntoResponse, ApiError> {
    let actor = validate_actor_name(&b.external_actor)?;
    let (mut t, rec, auth_mode, scope, target_kind) = resolve_share(&s, &code).await?;
    require_allowed(authorize_public(&s, &jar, &rec, auth_mode).await?)?;
    if target_kind != TargetKind::WorkItem {
        return Err(map_share_err(ShareError::ActionNotAllowed));
    }
    let it = cm_store::work::get_item(&mut t, rec.target_id).await?;
    let item_open = !matches!(it.status.as_str(), "done" | "cancelled");
    ds::check_action(scope, ShareAction::Deliver, item_open).map_err(map_share_err)?;

    let ip = client_ip(&headers);
    let detail: String;
    if let Some(spec) = b.spec_id {
        if b.value.chars().count() > 10_000 {
            return Err(ApiError::bad_request("value is too long"));
        }
        st::external_submit_deliverable(&mut t, &rec, &actor, spec, &b.value, None).await?;
        detail = format!(
            "deliverable {}",
            b.value.trim().chars().take(80).collect::<String>()
        );
    } else {
        let note = b.note.trim();
        if note.is_empty() || note.chars().count() > 4000 {
            return Err(ApiError::bad_request("note must be 1–4000 characters"));
        }
        st::external_comment(&mut t, &rec, &actor, note).await?;
        detail = note.chars().take(120).collect();
    }
    st::record_access(&mut t, &rec, "deliver", &actor, &ip, &detail).await?;
    let label = it.key.as_deref().unwrap_or(&it.title);
    st::notify_external_activity(
        &mut t,
        &rec,
        &format!("外部协同提交：{label}"),
        &format!("{actor} 通过外部短链 {} 提交了内容：{detail}", rec.code),
    )
    .await?;
    t.commit().await?;
    Ok(StatusCode::CREATED)
}

pub async fn public_upload(
    State(s): State<AppState>,
    Path(code): Path<String>,
    jar: CookieJar,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    // Pre-check share authorization, scope, target open state, and existing quota before accepting bytes.
    let (tenant_id, share_id, existing_files, existing_bytes, max_files, max_bytes) = {
        let (mut t, rec, auth_mode, scope, target_kind) = resolve_share(&s, &code).await?;
        require_allowed(authorize_public(&s, &jar, &rec, auth_mode).await?)?;
        if target_kind != TargetKind::WorkItem {
            return Err(map_share_err(ShareError::ActionNotAllowed));
        }
        let it = cm_store::work::get_item(&mut t, rec.target_id).await?;
        let item_open = !matches!(it.status.as_str(), "done" | "cancelled");
        ds::check_action(scope, ShareAction::Deliver, item_open).map_err(map_share_err)?;
        t.commit().await?;
        (
            rec.tenant_id,
            rec.id,
            rec.uploaded_files,
            rec.uploaded_bytes,
            rec.max_files,
            rec.max_bytes,
        )
    };

    let mut actor_raw = String::new();
    let mut spec_id: Option<Uuid> = None;
    let mut uploaded: Vec<(Uuid, String, String, crate::storage::Stored)> = Vec::new();
    let mut batch_bytes: i64 = 0;

    let parse_res: Result<(), ApiError> = async {
        while let Some(field) = form
            .next_field()
            .await
            .map_err(|e| ApiError::bad_request(e.to_string()))?
        {
            match field.name() {
                Some("external_actor") => {
                    actor_raw = field
                        .text()
                        .await
                        .map_err(|e| ApiError::bad_request(e.to_string()))?;
                }
                Some("spec_id") => {
                    let v = field
                        .text()
                        .await
                        .map_err(|e| ApiError::bad_request(e.to_string()))?;
                    if !v.trim().is_empty() {
                        spec_id = Some(
                            v.trim()
                                .parse()
                                .map_err(|_| ApiError::bad_request("bad spec_id"))?,
                        );
                    }
                }
                Some("file") => {
                    let file_name = clean_name(field.file_name().unwrap_or("file"));
                    let mime = field
                        .content_type()
                        .unwrap_or("application/octet-stream")
                        .to_ascii_lowercase();
                    ds::check_external_file(&file_name, &mime).map_err(map_share_err)?;
                    ds::check_upload_quota(
                        existing_files,
                        existing_bytes,
                        uploaded.len() as i64 + 1,
                        batch_bytes,
                        max_files,
                        max_bytes,
                    )
                    .map_err(map_share_err)?;
                    let id = Uuid::now_v7();
                    let stored = s
                        .storage
                        .put(tenant_id, id, field, EXTERNAL_MAX_FILE_BYTES)
                        .await
                        .map_err(|e| match e {
                            StorageError::TooLarge => ApiError::new(
                                StatusCode::PAYLOAD_TOO_LARGE,
                                "too_large",
                                "external file is larger than 50 MB",
                            ),
                            StorageError::Upload(m) => ApiError::bad_request(m),
                            StorageError::Io(e) => {
                                tracing::error!(error = %e, "external storage write failed");
                                ApiError::new(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "internal",
                                    "could not store the file",
                                )
                            }
                        })?;
                    batch_bytes = batch_bytes.saturating_add(stored.size);
                    uploaded.push((id, file_name, mime, stored));
                    ds::check_upload_quota(
                        existing_files,
                        existing_bytes,
                        uploaded.len() as i64,
                        batch_bytes,
                        max_files,
                        max_bytes,
                    )
                    .map_err(map_share_err)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    .await;

    if let Err(e) = parse_res {
        for (_, _, _, st) in &uploaded {
            s.storage.remove(&st.key).await;
        }
        return Err(e);
    }
    if uploaded.is_empty() {
        return Err(ApiError::bad_request("no file in the upload"));
    }
    let actor = match validate_actor_name(&actor_raw) {
        Ok(a) => a,
        Err(e) => {
            for (_, _, _, st) in &uploaded {
                s.storage.remove(&st.key).await;
            }
            return Err(e);
        }
    };

    let ip = client_ip(&headers);
    let result: Result<Vec<st::PublicAttachment>, ApiError> = async {
        let (mut t, rec, auth_mode, scope, _) = resolve_share(&s, &code).await?;
        if rec.id != share_id {
            return Err(StoreError::NotFound.into());
        }
        require_allowed(authorize_public(&s, &jar, &rec, auth_mode).await?)?;
        let it = cm_store::work::get_item(&mut t, rec.target_id).await?;
        let item_open = !matches!(it.status.as_str(), "done" | "cancelled");
        ds::check_action(scope, ShareAction::Deliver, item_open).map_err(map_share_err)?;
        ds::check_upload_quota(
            rec.uploaded_files,
            rec.uploaded_bytes,
            uploaded.len() as i64,
            batch_bytes,
            rec.max_files,
            rec.max_bytes,
        )
        .map_err(map_share_err)?;

        let mut rows = Vec::new();
        for (id, name, mime, stored) in &uploaded {
            let row = st::external_create_attachment(
                &mut t,
                &rec,
                &actor,
                *id,
                kind_for(mime),
                name,
                mime,
                stored.size,
                &stored.sha256,
                &stored.key,
            )
            .await?;
            if let Some(spec) = spec_id {
                st::external_submit_deliverable(&mut t, &rec, &actor, spec, "", Some(row.id))
                    .await?;
            }
            rows.push(row);
        }
        let names = rows
            .iter()
            .map(|r| r.file_name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        st::record_access(&mut t, &rec, "upload", &actor, &ip, &names).await?;
        let label = it.key.as_deref().unwrap_or(&it.title);
        st::notify_external_activity(
            &mut t,
            &rec,
            &format!("外部上传附件：{label}"),
            &format!("{actor} 通过外部短链 {} 上传了：{}", rec.code, names),
        )
        .await?;
        t.commit().await?;
        Ok(rows)
    }
    .await;

    if result.is_err() {
        for (_, _, _, st) in &uploaded {
            s.storage.remove(&st.key).await;
        }
    }
    Ok((StatusCode::CREATED, Json(result?)))
}

#[derive(Deserialize)]
pub struct ExternalAcceptBody {
    external_actor: String,
    decision: String,
    #[serde(default)]
    note: String,
}

pub async fn public_accept(
    State(s): State<AppState>,
    Path(code): Path<String>,
    jar: CookieJar,
    headers: HeaderMap,
    Json(b): Json<ExternalAcceptBody>,
) -> Result<impl IntoResponse, ApiError> {
    let actor = validate_actor_name(&b.external_actor)?;
    if !matches!(b.decision.as_str(), "approved" | "changes_requested") {
        return Err(ApiError::bad_request(
            "decision must be approved or changes_requested",
        ));
    }
    let note = b.note.trim();
    if b.decision == "changes_requested" && note.is_empty() {
        return Err(ApiError::bad_request(
            "a reason is required when requesting changes",
        ));
    }
    if note.chars().count() > 4000 {
        return Err(ApiError::bad_request("note is too long"));
    }

    let (mut t, rec, auth_mode, scope, target_kind) = resolve_share(&s, &code).await?;
    require_allowed(authorize_public(&s, &jar, &rec, auth_mode).await?)?;
    if target_kind != TargetKind::WorkItem {
        return Err(map_share_err(ShareError::ActionNotAllowed));
    }
    let it = cm_store::work::get_item(&mut t, rec.target_id).await?;
    let item_open = !matches!(it.status.as_str(), "done" | "cancelled");
    ds::check_action(scope, ShareAction::Accept, item_open).map_err(map_share_err)?;

    let ip = client_ip(&headers);
    st::external_accept(&mut t, &rec, &actor, &b.decision, note).await?;
    let detail = if note.is_empty() {
        b.decision.clone()
    } else {
        format!(
            "{}: {}",
            b.decision,
            note.chars().take(120).collect::<String>()
        )
    };
    st::record_access(&mut t, &rec, "accept", &actor, &ip, &detail).await?;
    let label = it.key.as_deref().unwrap_or(&it.title);
    let verb = if b.decision == "approved" {
        "确认验收通过"
    } else {
        "提出修改意见"
    };
    st::notify_external_activity(
        &mut t,
        &rec,
        &format!("外部验收反馈：{label}"),
        &format!("{actor} 通过外部短链 {} {verb}：{}", rec.code, note),
    )
    .await?;
    t.commit().await?;
    Ok(StatusCode::CREATED)
}

pub async fn public_download_attachment(
    State(s): State<AppState>,
    Path((code, att_id)): Path<(String, Uuid)>,
    jar: CookieJar,
) -> Result<Response, ApiError> {
    let (mut t, rec, auth_mode, _, target_kind) = resolve_share(&s, &code).await?;
    require_allowed(authorize_public(&s, &jar, &rec, auth_mode).await?)?;
    if target_kind != TargetKind::WorkItem {
        return Err(StoreError::NotFound.into());
    }
    let a = st::get_external_attachment(&mut t, rec.id, rec.target_id, att_id).await?;
    t.commit().await?;
    serve_file_forced(&s, &a.object_key, &a.file_name).await
}
