//! Phase 7 API: external collaboration short links (none / pin / login auth,
//! read / deliver / accept scopes, data sanitization, upload quotas, forced
//! attachment downloads, Scheme B attribution, tenant isolation, revocation).
//! Needs DATABASE_URL (non-superuser); skipped otherwise.

mod common;
use common::*;

#[allow(clippy::too_many_arguments)]
async fn upload_external(
    app: &axum::Router,
    code: &str,
    cookie: Option<&str>,
    actor: &str,
    name: &str,
    mime: &str,
    data: &[u8],
    spec_id: Option<&str>,
) -> Res {
    let boundary = "XEXTBOUNDARYX";
    let mut body = Vec::new();
    body.extend(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"external_actor\"\r\n\r\n{actor}\r\n"
        )
        .as_bytes(),
    );
    if let Some(s) = spec_id {
        body.extend(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"spec_id\"\r\n\r\n{s}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend(data);
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut req = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/public/shares/{code}/attachments"))
        .header(CSRF_HEADER, "cm")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        );
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    send(app, req.body(Body::from(body)).expect("request")).await
}

#[tokio::test]
async fn external_project_share_sanitizes_internal_data_and_sets_security_headers() {
    let Some(app) = app().await else { return };
    let (admin, _member, dev_id) = company(&app).await;
    let (other_admin, _, _) = company(&app).await;

    let p = call(
        &app,
        "POST",
        "/api/v1/projects",
        Some(&admin),
        Some(json!({
            "key": "SHP",
            "name": "客户门户升级",
            "labour_budget_minor": 9_999_900,
            "planned_start": "2026-11-01",
            "planned_end": "2026-12-01"
        })),
    )
    .await;
    assert_eq!(p.status, StatusCode::CREATED);
    let pid = id(&p);

    let it = call(
        &app,
        "POST",
        &format!("/api/v1/projects/{pid}/items"),
        Some(&admin),
        Some(json!({
            "kind": "task",
            "title": "首页视觉设计",
            "description": "内部备注：别让客户看到报价底线",
            "holder_user_id": dev_id,
            "estimate_minutes": 600
        })),
    )
    .await;
    assert_eq!(it.status, StatusCode::CREATED);

    // Project share only allows read scope.
    let bad = call(
        &app,
        "POST",
        "/api/v1/shares",
        Some(&admin),
        Some(json!({
            "target_kind": "project",
            "target_id": pid,
            "auth_mode": "none",
            "scope": "deliver"
        })),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Other tenant cannot create share for our project.
    let foreign = call(
        &app,
        "POST",
        "/api/v1/shares",
        Some(&other_admin),
        Some(json!({
            "target_kind": "project",
            "target_id": pid,
            "auth_mode": "none",
            "scope": "read"
        })),
    )
    .await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND);

    // Create sanitized public read link.
    let sh = call(
        &app,
        "POST",
        "/api/v1/shares",
        Some(&admin),
        Some(json!({
            "target_kind": "project",
            "target_id": pid,
            "auth_mode": "none",
            "scope": "read",
            "title": "项目周进度",
            "external_note": "每周五更新进度",
            "expires_in_days": 14
        })),
    )
    .await;
    assert_eq!(sh.status, StatusCode::CREATED, "{:?}", sh.json);
    let code = sh.json["code"].as_str().expect("code").to_owned();
    let share_id = id(&sh);

    // Anonymous caller reads sanitized view; verify security headers & absence of internal secrets.
    let view = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}"),
        None,
        None,
    )
    .await;
    assert_eq!(view.status, StatusCode::OK, "{:?}", view.json);
    assert_eq!(view.json["status"], "ok");
    assert_eq!(view.json["project"]["key"], "SHP");
    assert!(view.json["project"].get("labour_budget_minor").is_none());
    assert!(view.json["project"].get("cost").is_none());
    assert!(view.json["project"].get("logged_minutes").is_none());
    assert!(view.json["project"]["items"][0]
        .get("description")
        .is_none());
    assert_eq!(
        view.headers
            .get("x-robots-tag")
            .and_then(|v| v.to_str().ok()),
        Some("noindex, nofollow")
    );
    assert_eq!(
        view.headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );

    // Revoke immediately blocks subsequent access.
    let rev = call(
        &app,
        "POST",
        &format!("/api/v1/shares/{share_id}/revoke"),
        Some(&admin),
        Some(json!({})),
    )
    .await;
    assert_eq!(rev.status, StatusCode::OK);
    let after = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}"),
        None,
        None,
    )
    .await;
    assert_eq!(after.status, StatusCode::GONE);
    assert_eq!(after.json["code"], "share_revoked");
}

#[tokio::test]
async fn pin_protected_deliver_and_accept_flows_with_attribution_and_file_safety() {
    let Some(app) = app().await else { return };
    let (admin, member, dev_id) = company(&app).await;
    let (other_admin, _, _) = company(&app).await;

    let p = call(
        &app,
        "POST",
        "/api/v1/projects",
        Some(&admin),
        Some(json!({ "key": "EXT", "name": "外包联调" })),
    )
    .await;
    let pid = id(&p);
    let it = call(
        &app,
        "POST",
        &format!("/api/v1/projects/{pid}/items"),
        Some(&admin),
        Some(json!({
            "kind": "task",
            "title": "导出视觉切图",
            "holder_user_id": dev_id
        })),
    )
    .await;
    let item_id = id(&it);

    // Add a file deliverable spec.
    let sp = call(
        &app,
        "POST",
        &format!("/api/v1/items/{item_id}/deliverables"),
        Some(&admin),
        Some(json!({ "kind": "file", "min_count": 1, "required": true, "instructions": "上传打包文件" })),
    )
    .await;
    assert_eq!(sp.status, StatusCode::CREATED);
    let spec_id = id(&sp);

    // Internal private attachment (default external_visible = false) must NOT be exposed.
    let priv_att = upload(
        &app,
        &admin,
        &item_id,
        "internal-cost.txt",
        "text/plain",
        b"secret cost",
        None,
    )
    .await;
    assert_eq!(priv_att.status, StatusCode::CREATED);
    let priv_att_id = priv_att.json[0]["id"].as_str().expect("id").to_owned();

    // Create PIN-protected deliver share link with max_files = 1.
    let sh = call(
        &app,
        "POST",
        "/api/v1/shares",
        Some(&admin),
        Some(json!({
            "target_kind": "work_item",
            "target_id": item_id,
            "auth_mode": "pin",
            "pin": "8842",
            "scope": "deliver",
            "external_note": "请上传切图压缩包",
            "max_files": 1,
            "expires_in_days": 7
        })),
    )
    .await;
    assert_eq!(sh.status, StatusCode::CREATED, "{:?}", sh.json);
    let code = sh.json["code"].as_str().expect("code").to_owned();

    // Before unlock -> pin_required with no item payload.
    let locked = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}"),
        None,
        None,
    )
    .await;
    assert_eq!(locked.status, StatusCode::OK);
    assert_eq!(locked.json["status"], "pin_required");
    assert!(locked.json.get("item").is_none());

    // Wrong PIN -> 401.
    let bad_pin = call(
        &app,
        "POST",
        &format!("/api/v1/public/shares/{code}/unlock"),
        None,
        Some(json!({ "pin": "0000" })),
    )
    .await;
    assert_eq!(bad_pin.status, StatusCode::UNAUTHORIZED);

    // Correct PIN -> scoped cookie issued.
    let ok_pin = call(
        &app,
        "POST",
        &format!("/api/v1/public/shares/{code}/unlock"),
        None,
        Some(json!({ "pin": "8842" })),
    )
    .await;
    assert_eq!(ok_pin.status, StatusCode::NO_CONTENT);
    let pin_cookie = ok_pin.cookie.expect("pin cookie");

    // Unlocked view hides internal private attachment.
    let unlocked = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}"),
        Some(&pin_cookie),
        None,
    )
    .await;
    assert_eq!(unlocked.status, StatusCode::OK);
    assert_eq!(unlocked.json["status"], "ok");
    assert_eq!(
        unlocked.json["item"]["attachments"]
            .as_array()
            .expect("attachments")
            .len(),
        0
    );

    // Attempting to download the private attachment via the share link is blocked (404).
    let steal = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}/attachments/{priv_att_id}"),
        Some(&pin_cookie),
        None,
    )
    .await;
    assert_eq!(steal.status, StatusCode::NOT_FOUND);

    // Dangerous file types (.svg) are rejected.
    let evil = upload_external(
        &app,
        &code,
        Some(&pin_cookie),
        "外包张工",
        "xss.svg",
        "image/svg+xml",
        b"<svg onload=alert(1)/>",
        Some(&spec_id),
    )
    .await;
    assert_eq!(evil.status, StatusCode::BAD_REQUEST);
    assert_eq!(evil.json["code"], "unsafe_file");

    // Safe upload succeeds, links deliverable, and forces attachment download header.
    let good = upload_external(
        &app,
        &code,
        Some(&pin_cookie),
        "外包张工",
        "assets.zip",
        "application/zip",
        b"PK\x03\x04demo",
        Some(&spec_id),
    )
    .await;
    assert_eq!(good.status, StatusCode::CREATED, "{:?}", good.json);
    let ext_att_id = good.json[0]["id"].as_str().expect("id").to_owned();

    // Quota (max_files = 1) blocks a second upload.
    let over = upload_external(
        &app,
        &code,
        Some(&pin_cookie),
        "外包张工",
        "extra.txt",
        "text/plain",
        b"too many",
        None,
    )
    .await;
    assert_eq!(over.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(over.json["code"], "quota_exceeded");

    // Downloading external file forces Content-Disposition: attachment (both public & internal).
    let dl_pub = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{code}/attachments/{ext_att_id}"),
        Some(&pin_cookie),
        None,
    )
    .await;
    assert_eq!(dl_pub.status, StatusCode::OK);
    assert!(dl_pub
        .headers
        .get(header::CONTENT_DISPOSITION)
        .expect("content-disposition")
        .to_str()
        .expect("header str")
        .starts_with("attachment;"));

    let dl_int = call(
        &app,
        "GET",
        &format!("/api/v1/attachments/{ext_att_id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(dl_int.status, StatusCode::OK);
    assert!(dl_int
        .headers
        .get(header::CONTENT_DISPOSITION)
        .expect("content-disposition")
        .to_str()
        .expect("header str")
        .starts_with("attachment;"));

    // Verify Scheme B attribution on internal item detail + inbox notification for holder.
    let detail = call(
        &app,
        "GET",
        &format!("/api/v1/items/{item_id}"),
        Some(&member),
        None,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK);
    let subs = detail.json["submissions"].as_array().expect("submissions");
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0]["external_actor"], "外包张工");
    assert!(subs[0]["share_link_id"].is_string());

    let inbox = call(&app, "GET", "/api/v1/inbox", Some(&member), None).await;
    assert!(inbox.json["notifications"]
        .as_array()
        .expect("notifications")
        .iter()
        .any(|n| n["kind"] == "external_collab"));

    // Login-authenticated share only allows members of the same company.
    let login_sh = call(
        &app,
        "POST",
        "/api/v1/shares",
        Some(&admin),
        Some(json!({
            "target_kind": "work_item",
            "target_id": item_id,
            "auth_mode": "login",
            "scope": "accept",
            "expires_in_days": 7
        })),
    )
    .await;
    assert_eq!(login_sh.status, StatusCode::CREATED);
    let lcode = login_sh.json["code"].as_str().expect("code").to_owned();

    // Anonymous or other-company user sees login_required.
    let anon = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{lcode}"),
        None,
        None,
    )
    .await;
    assert_eq!(anon.json["status"], "login_required");
    let foreign = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{lcode}"),
        Some(&other_admin),
        None,
    )
    .await;
    assert_eq!(foreign.json["status"], "login_required");

    // Same-company member can open and record acceptance.
    let ok_login = call(
        &app,
        "GET",
        &format!("/api/v1/public/shares/{lcode}"),
        Some(&member),
        None,
    )
    .await;
    assert_eq!(ok_login.json["status"], "ok");

    let acc = call(
        &app,
        "POST",
        &format!("/api/v1/public/shares/{lcode}/accept"),
        Some(&member),
        Some(json!({
            "external_actor": "客户代表李总",
            "decision": "approved",
            "note": "验收通过"
        })),
    )
    .await;
    assert_eq!(acc.status, StatusCode::CREATED);
}
