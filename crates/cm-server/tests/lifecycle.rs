//! Phase 6 API: expense requests through phase manager → Finance → payment →
//! receipt, configurable routes, trips with delegated bookings, contracts with
//! files and milestones, visibility, expense budgets and alerts, project file.
//! Needs DATABASE_URL (non-superuser); skipped otherwise.

mod common;
use common::*;

async fn doc(app: &axum::Router, cookie: &str, owner: &str, label: &str, name: &str) -> Res {
    let boundary = "XBOUNDARYX";
    let mut body = Vec::new();
    body.extend(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"label\"\r\n\r\n{label}\r\n"
        )
        .as_bytes(),
    );
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/pdf\r\n\r\n%PDF-1.4 test\r\n--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/{owner}/documents"))
        .header(CSRF_HEADER, "cm")
        .header(header::COOKIE, cookie)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .expect("request");
    send(app, req).await
}

fn waiting(r: &Res) -> Vec<String> {
    r.json["waiting_for"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn decide(app: &axum::Router, who: &str, claim: &str, body: Value) -> Res {
    call(
        app,
        "POST",
        &format!("/api/v1/claims/{claim}/decide"),
        Some(who),
        Some(body),
    )
    .await
}

#[tokio::test]
async fn expense_request_lifecycle() {
    let Some(app) = app().await else { return };
    let (admin, dev, dev_id) = company(&app).await;
    let (pm, pm_id) = member(&app, &admin, "林晓").await;
    let (lead, lead_id) = member(&app, &admin, "陈工").await;
    let (fin, fin_id) = member(&app, &admin, "财务赵").await;
    let (assistant, assistant_id) = member(&app, &admin, "行政周").await;
    let (stranger, stranger_id) = member(&app, &admin, "路人").await;
    let r = call(
        &app,
        "PUT",
        &format!("/api/v1/members/{fin_id}/flags"),
        Some(&admin),
        Some(json!({ "is_admin": false, "is_finance": true })),
    )
    .await;
    assert!(r.status.is_success(), "{:?}", r.json);

    let p = call(
        &app,
        "POST",
        "/api/v1/projects",
        Some(&admin),
        Some(json!({ "key": "ERP", "name": "定制 ERP", "owner_id": pm_id, "currency": "CNY" })),
    )
    .await;
    assert_eq!(p.status, StatusCode::CREATED, "{:?}", p.json);
    let pid = id(&p);
    let phase = id(&call(&app, "POST", &format!("/api/v1/projects/{pid}/items"), Some(&pm), Some(json!({ "kind": "phase", "title": "需求调研", "holder_user_id": lead_id, "planned_start": "2026-11-01", "planned_end": "2026-11-30" }))).await);
    let bare_phase = id(&call(&app, "POST", &format!("/api/v1/projects/{pid}/items"), Some(&pm), Some(json!({ "kind": "phase", "title": "实施", "planned_start": "2026-12-01", "planned_end": "2026-12-30" }))).await);

    // Expense budget and an alert at 50 % (Finance only).
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v1/projects/{pid}/expense-budget"),
            Some(&pm),
            Some(json!({ "budget_minor": 300_000 }))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v1/projects/{pid}/expense-budget"),
            Some(&fin),
            Some(json!({ "budget_minor": 300_000 }))
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v1/phases/{phase}/budget"),
            Some(&fin),
            Some(json!({ "budget_minor": 200_000 }))
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let th = call(
        &app,
        "POST",
        &format!("/api/v1/finance/projects/{pid}/thresholds"),
        Some(&fin),
        Some(json!({ "metric": "expense", "mode": "percent", "percent": 50, "level": "warn" })),
    )
    .await;
    assert_eq!(th.status, StatusCode::CREATED, "{:?}", th.json);

    // The developer files a reimbursement against the phase.
    let c = call(&app, "POST", "/api/v1/claims", Some(&dev), Some(json!({
        "kind": "reimbursement", "project_id": pid, "phase_id": phase, "title": "客户现场调研差旅",
        "justification": "客户要求现场梳理业务流程", "currency": "CNY",
        "lines": [
            { "spent_on": "2026-11-03", "category": "flight", "description": "上海-成都", "amount_minor": 120_000 },
            { "spent_on": "2026-11-04", "category": "hotel", "description": "2 晚", "amount_minor": 60_000 }
        ],
        "submit": true
    }))).await;
    assert_eq!(c.status, StatusCode::CREATED, "{:?}", c.json);
    let cid = id(&c);
    assert_eq!(c.json["status"], "in_approval");
    assert_eq!(c.json["amount_minor"], 180_000);
    assert_eq!(waiting(&c), vec![lead_id.clone()]);
    assert!(c.json["key"].as_str().unwrap_or("").starts_with("EXPR-"));

    // Visibility: the PM sees it, a stranger does not.
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/api/v1/claims/{cid}"),
            Some(&pm),
            None
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/api/v1/claims/{cid}"),
            Some(&stranger),
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    // Receipts, versioned by label.
    assert_eq!(
        doc(&app, &dev, &format!("claims/{cid}"), "receipt", "a.pdf")
            .await
            .status,
        StatusCode::CREATED
    );
    let d2 = doc(&app, &dev, &format!("claims/{cid}"), "receipt", "b.pdf").await;
    assert_eq!(d2.json[0]["version"], 2, "{:?}", d2.json);
    assert_eq!(
        doc(
            &app,
            &stranger,
            &format!("claims/{cid}"),
            "receipt",
            "x.pdf"
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // Not your turn; the phase manager adds the PM after themselves.
    assert_eq!(
        decide(&app, &dev, &cid, json!({ "action": "approve" }))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let to_approve = call(
        &app,
        "GET",
        "/api/v1/claims?view=to_approve",
        Some(&lead),
        None,
    )
    .await;
    assert_eq!(to_approve.json.as_array().map(Vec::len), Some(1));
    let r = decide(
        &app,
        &lead,
        &cid,
        json!({ "action": "forward", "to_user": pm_id, "note": "金额较大，请项目经理确认" }),
    )
    .await;
    assert_eq!(waiting(&r), vec![pm_id.clone()], "{:?}", r.json);
    let r = decide(&app, &pm, &cid, json!({ "action": "approve" })).await;
    let mut fin_step = vec![
        fin_id.clone(),
        waiting(&r)
            .into_iter()
            .find(|u| *u != fin_id)
            .unwrap_or_default(),
    ];
    fin_step.sort();
    let mut got = waiting(&r);
    got.sort();
    assert_eq!(
        got, fin_step,
        "finance step = Finance people (incl. the admin)"
    );

    // Finance sends it back: a reason is required.
    assert_eq!(
        decide(&app, &fin, &cid, json!({ "action": "return" }))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let r = decide(
        &app,
        &fin,
        &cid,
        json!({ "action": "return", "note": "缺少酒店发票" }),
    )
    .await;
    assert_eq!(r.json["status"], "returned");
    let inbox = call(&app, "GET", "/api/v1/inbox", Some(&dev), None).await;
    assert!(
        inbox.json.to_string().contains("缺少酒店发票"),
        "{}",
        inbox.json
    );

    // Fix and resubmit: the route starts again (round 2).
    let r = call(&app, "PUT", &format!("/api/v1/claims/{cid}"), Some(&dev), Some(json!({
        "kind": "reimbursement", "project_id": pid, "phase_id": phase, "title": "客户现场调研差旅",
        "justification": "客户要求现场梳理业务流程", "currency": "CNY",
        "lines": [
            { "spent_on": "2026-11-03", "category": "flight", "amount_minor": 120_000 },
            { "spent_on": "2026-11-04", "category": "hotel", "description": "2 晚，附发票", "amount_minor": 60_000 }
        ],
        "submit": true
    }))).await;
    assert_eq!(r.json["status"], "in_approval", "{:?}", r.json);
    assert_eq!(waiting(&r), vec![lead_id.clone()]);
    decide(&app, &lead, &cid, json!({ "action": "approve" })).await;
    let r = decide(
        &app,
        &fin,
        &cid,
        json!({ "action": "approve", "note": "ok" }),
    )
    .await;
    assert_eq!(r.json["status"], "approved", "{:?}", r.json);
    assert_eq!(r.json["project_amount_minor"], 180_000);

    // Expenses count toward cost and the 50 % alert fired.
    let f = call(
        &app,
        "GET",
        &format!("/api/v1/finance/projects/{pid}"),
        Some(&fin),
        None,
    )
    .await;
    assert_eq!(
        f.json["cost"]["expense_minor"], 180_000,
        "{:?}",
        f.json["cost"]
    );
    assert_eq!(f.json["cost"]["total_minor"], 180_000);
    assert!(
        f.json["alerts"].as_array().is_some_and(|a| !a.is_empty()),
        "{:?}",
        f.json["alerts"]
    );
    let pf = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&pm),
        None,
    )
    .await;
    assert_eq!(
        pf.json["expenses"]["total_minor"], 180_000,
        "{:?}",
        pf.json["expenses"]
    );
    let by_phase = pf.json["expenses"]["by_phase"]
        .as_array()
        .expect("phases")
        .clone();
    let first = by_phase
        .iter()
        .find(|x| x["phase_id"] == phase.as_str())
        .expect("phase row");
    assert_eq!(first["spent_minor"], 180_000);
    assert_eq!(first["budget_minor"], 200_000);
    assert!(pf.json["expenses"]["by_category"]
        .to_string()
        .contains("flight"));
    let tl = pf.json["timeline"].to_string();
    assert!(
        tl.contains("缺少酒店发票") && tl.contains("forward"),
        "{tl}"
    );
    // A plain member sees the timeline but not the expense summary.
    let pf = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&stranger),
        None,
    )
    .await;
    assert!(pf.json["expenses"].is_null());
    assert!(!pf.json["timeline"].to_string().contains("缺少酒店发票"));

    // Finance pays; the applicant confirms receipt.
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/claims/{cid}/pay"),
            Some(&pm),
            Some(json!({ "reference": "x" }))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let to_pay = call(&app, "GET", "/api/v1/claims?view=to_pay", Some(&fin), None).await;
    assert_eq!(to_pay.json.as_array().map(Vec::len), Some(1));
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/claims/{cid}/pay"),
        Some(&fin),
        Some(json!({ "reference": "BANK-20261105-01" })),
    )
    .await;
    assert_eq!(r.json["status"], "paid", "{:?}", r.json);
    let w = call(&app, "GET", "/api/v1/approvals/waiting", Some(&dev), None).await;
    assert_eq!(w.json["to_confirm"].as_array().map(Vec::len), Some(1));
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/claims/{cid}/close"),
        Some(&dev),
        Some(json!({})),
    )
    .await;
    assert_eq!(r.json["status"], "closed");

    // Trip: approved by the phase manager, booking delegated to the assistant.
    let trip = call(&app, "POST", "/api/v1/claims", Some(&dev), Some(json!({
        "kind": "trip", "project_id": pid, "phase_id": phase, "title": "第二次现场调研", "justification": "确认原型",
        "currency": "CNY", "destination": "成都", "depart_on": "2026-11-20", "return_on": "2026-11-22",
        "travellers": [dev_id, lead_id], "lines": [{ "category": "flight", "amount_minor": 240_000 }], "submit": true
    }))).await;
    let tid = id(&trip);
    assert!(trip.json["key"]
        .as_str()
        .unwrap_or("")
        .starts_with("TRIPR-"));
    // The traveller lead is the phase manager and not the applicant, so they approve.
    let r = decide(&app, &lead, &tid, json!({ "action": "approve" })).await;
    assert_eq!(r.json["status"], "approved", "{:?}", r.json);
    let b = call(
        &app,
        "POST",
        &format!("/api/v1/claims/{tid}/bookings"),
        Some(&dev),
        Some(json!({ "to_user": assistant_id, "title": "订 11/20 上海-成都机票 2 张" })),
    )
    .await;
    assert_eq!(b.status, StatusCode::CREATED, "{:?}", b.json);
    assert_eq!(b.json["holder_user_id"], assistant_id.as_str());
    assert_eq!(b.json["claim_id"], tid.as_str());
    // The assistant can open the trip they book for; the stranger cannot ask for bookings.
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/api/v1/claims/{tid}"),
            Some(&assistant),
            None
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/claims/{tid}/bookings"),
            Some(&stranger),
            Some(json!({ "to_user": assistant_id, "title": "x" }))
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    // Actual costs filed against the trip.
    let child = call(&app, "POST", "/api/v1/claims", Some(&assistant), Some(json!({
        "kind": "payment", "project_id": pid, "phase_id": phase, "parent_id": tid, "title": "机票款", "justification": "TRIP 机票",
        "currency": "CNY", "payee": "航旅公司", "lines": [{ "category": "flight", "amount_minor": 236_000 }]
    }))).await;
    assert_eq!(child.status, StatusCode::CREATED, "{:?}", child.json);
    let t = call(
        &app,
        "GET",
        &format!("/api/v1/claims/{tid}"),
        Some(&dev),
        None,
    )
    .await;
    assert_eq!(t.json["bookings"].as_array().map(Vec::len), Some(1));
    assert_eq!(t.json["children"].as_array().map(Vec::len), Some(1));
    // A trip is not itself cost.
    let pf = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&fin),
        None,
    )
    .await;
    assert_eq!(pf.json["expenses"]["total_minor"], 180_000);

    // The PM files on a phase without a manager: their own step is NOT skipped;
    // an independent admin substitutes for step 0 before Finance decides step 1.
    let own = call(&app, "POST", "/api/v1/claims", Some(&pm), Some(json!({
        "kind": "purchase", "project_id": pid, "phase_id": bare_phase, "title": "测试服务器", "justification": "实施环境",
        "currency": "CNY", "lines": [{ "category": "equipment", "amount_minor": 50_000 }], "submit": true
    }))).await;
    assert_eq!(own.json["status"], "in_approval", "{:?}", own.json);
    assert!(!waiting(&own).contains(&pm_id), "{:?}", own.json);
    assert!(!waiting(&own).contains(&fin_id), "{:?}", own.json);
    let own_id = id(&own);
    let own_step1 = decide(&app, &admin, &own_id, json!({ "action": "approve" })).await;
    assert_eq!(
        own_step1.json["status"], "in_approval",
        "{:?}",
        own_step1.json
    );
    assert!(
        waiting(&own_step1).contains(&fin_id),
        "{:?}",
        own_step1.json
    );

    // A big-payment route: above 1,000,000.00 the stranger signs off before Finance.
    let r = call(&app, "POST", "/api/v1/approval-routes", Some(&fin), Some(json!({ "subject": "payment", "name": "大额", "min_amount_minor": 100_000_000, "steps": [{ "kind": "user", "user_id": stranger_id }, { "kind": "finance" }] }))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = call(&app, "POST", "/api/v1/approval-routes", Some(&admin), Some(json!({ "subject": "payment", "name": "大额", "min_amount_minor": 100_000_000, "steps": [{ "kind": "user", "user_id": stranger_id }, { "kind": "finance" }] }))).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json);
    let big = call(&app, "POST", "/api/v1/claims", Some(&dev), Some(json!({
        "kind": "payment", "project_id": pid, "title": "外包开发首付款", "justification": "合同约定", "currency": "CNY",
        "payee": "某软件公司", "lines": [{ "category": "outsourcing", "amount_minor": 150_000_000 }], "submit": true
    }))).await;
    assert_eq!(waiting(&big), vec![stranger_id.clone()], "{:?}", big.json);
    let small = call(&app, "POST", "/api/v1/claims", Some(&dev), Some(json!({
        "kind": "payment", "project_id": pid, "phase_id": phase, "title": "云服务器", "justification": "测试", "currency": "CNY",
        "lines": [{ "category": "software", "amount_minor": 10_000 }], "submit": true
    }))).await;
    assert_eq!(waiting(&small), vec![lead_id.clone()]);
    // Withdraw.
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/claims/{}/cancel", id(&small)),
        Some(&dev),
        Some(json!({})),
    )
    .await;
    assert_eq!(r.json["status"], "cancelled");
    let routes = call(&app, "GET", "/api/v1/approval-routes", Some(&dev), None).await;
    assert!(
        routes.json.as_array().is_some_and(|a| a.len() >= 7),
        "{:?}",
        routes.json
    );
}

#[tokio::test]
async fn contracts_with_files_milestones_and_visibility() {
    let Some(app) = app().await else { return };
    let (admin, dev, dev_id) = company(&app).await;
    let (pm, pm_id) = member(&app, &admin, "林晓").await;
    let (viewer, viewer_id) = member(&app, &admin, "法务钱").await;
    let p = call(
        &app,
        "POST",
        "/api/v1/projects",
        Some(&admin),
        Some(json!({ "key": "MES", "name": "MES 定制", "owner_id": pm_id, "currency": "CNY" })),
    )
    .await;
    let pid = id(&p);
    let phase = id(&call(&app, "POST", &format!("/api/v1/projects/{pid}/items"), Some(&pm), Some(json!({ "kind": "phase", "title": "上线", "planned_start": "2026-11-01", "planned_end": "2026-12-31" }))).await);
    // The developer works on the project.
    call(
        &app,
        "POST",
        &format!("/api/v1/projects/{pid}/items"),
        Some(&pm),
        Some(json!({ "kind": "task", "title": "接口", "holder_user_id": dev_id })),
    )
    .await;

    let c = call(&app, "POST", "/api/v1/contracts", Some(&pm), Some(json!({
        "project_id": pid, "title": "MES 系统开发合同", "counterparty": "某制造公司", "kind": "sales", "currency": "CNY",
        "amount_minor": 80_000_000, "starts_on": "2026-11-01", "ends_on": "2027-03-31", "summary": "三期付款", "submit": true
    }))).await;
    assert_eq!(c.status, StatusCode::CREATED, "{:?}", c.json);
    let ct = id(&c);
    assert!(c.json["key"].as_str().unwrap_or("").starts_with("CT-"));
    // The PM is the owner: step 0 is substituted by admin (not skipped), then Finance, then admin.
    assert_eq!(c.json["status"], "in_approval");
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/contracts/{ct}/decide"),
        Some(&admin),
        Some(json!({ "action": "approve" })),
    )
    .await;
    assert_eq!(r.json["status"], "in_approval", "{:?}", r.json);
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/contracts/{ct}/decide"),
        Some(&admin),
        Some(json!({ "action": "approve" })),
    )
    .await;
    assert_eq!(r.json["status"], "in_approval", "{:?}", r.json);
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/contracts/{ct}/decide"),
        Some(&admin),
        Some(json!({ "action": "approve" })),
    )
    .await;
    assert_eq!(r.json["status"], "approved", "{:?}", r.json);
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/contracts/{ct}/status"),
            Some(&pm),
            Some(json!({ "status": "signed" }))
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/contracts/{ct}/status"),
        Some(&pm),
        Some(json!({ "status": "signed", "signed_on": "2026-11-05" })),
    )
    .await;
    assert_eq!(r.json["status"], "signed", "{:?}", r.json);

    assert_eq!(
        doc(
            &app,
            &pm,
            &format!("contracts/{ct}"),
            "signed copy",
            "MES.pdf"
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let m = call(&app, "POST", &format!("/api/v1/contracts/{ct}/milestones"), Some(&pm), Some(json!({ "phase_id": phase, "title": "上线验收款", "due_on": "2026-12-31", "amount_minor": 24_000_000 }))).await;
    assert_eq!(m.status, StatusCode::CREATED, "{:?}", m.json);
    let r = call(
        &app,
        "POST",
        &format!("/api/v1/milestones/{}/status", id(&m)),
        Some(&pm),
        Some(json!({ "status": "settled", "settled_on": "2026-12-28" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let g = call(
        &app,
        "GET",
        &format!("/api/v1/contracts/{ct}"),
        Some(&dev),
        None,
    )
    .await;
    assert_eq!(
        g.status,
        StatusCode::OK,
        "project members see the project's contracts"
    );
    assert_eq!(g.json["contract"]["settled_minor"], 24_000_000);
    assert_eq!(g.json["milestones"][0]["phase_title"], "上线");
    assert_eq!(g.json["documents"].as_array().map(Vec::len), Some(1));
    // The developer may read but not change it.
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/contracts/{ct}/status"),
            Some(&dev),
            Some(json!({ "status": "completed" }))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    // Someone outside the project does not see it until made a contract viewer.
    let l = call(&app, "GET", "/api/v1/contracts", Some(&viewer), None).await;
    assert_eq!(l.json["contracts"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/api/v1/contracts/{ct}"),
            Some(&viewer),
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v1/members/{viewer_id}/contract-viewer"),
            Some(&pm),
            Some(json!({ "on": true }))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v1/members/{viewer_id}/contract-viewer"),
            Some(&admin),
            Some(json!({ "on": true }))
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let l = call(&app, "GET", "/api/v1/contracts", Some(&viewer), None).await;
    assert_eq!(l.json["contracts"].as_array().map(Vec::len), Some(1));
    assert_eq!(l.json["sees_all"], true);

    let pf = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&pm),
        None,
    )
    .await;
    let tl = pf.json["timeline"].to_string();
    assert!(
        tl.contains("signed") && tl.contains("milestone_settled"),
        "{tl}"
    );
    assert_eq!(pf.json["contracts"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn approval_blocks_self_delegate_forward_and_serializes_concurrent_actions() {
    let Some(app) = app().await else { return };
    let (admin, dev, dev_id) = company(&app).await;
    let (approver1, ap1_id) = member(&app, &admin, "审批甲").await;
    let (approver2, ap2_id) = member(&app, &admin, "审批乙").await;

    // Route with two candidate approvers on step 0 so we can test concurrent decisions.
    let rt = call(
        &app,
        "POST",
        "/api/v1/approval-routes",
        Some(&admin),
        Some(json!({
            "subject": "reimbursement",
            "name": "并发与防自审测试",
            "min_amount_minor": 0,
            "steps": [
                { "kind": "user", "user_id": ap1_id, "label": "初审" },
                { "kind": "user", "user_id": ap2_id, "label": "复审" }
            ]
        })),
    )
    .await;
    assert_eq!(rt.status, StatusCode::CREATED, "{:?}", rt.json);

    let r = call(
        &app,
        "POST",
        "/api/v1/claims",
        Some(&dev),
        Some(json!({
            "kind": "reimbursement",
            "title": "防自审测试单",
            "justification": "测试",
            "currency": "CNY",
            "lines": [{ "category": "other", "amount_minor": 10_000 }],
            "submit": true
        })),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json);
    let cid = id(&r);

    // BUG-5: Approver cannot delegate or forward the approval back to the applicant.
    for action in ["delegate", "forward"] {
        let bad = call(
            &app,
            "POST",
            &format!("/api/v1/claims/{cid}/decide"),
            Some(&approver1),
            Some(json!({ "action": action, "to_user": dev_id, "note": "转给申请人" })),
        )
        .await;
        assert_eq!(
            bad.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{:?}",
            bad.json
        );
    }

    // Same check on a contract owned by `dev`.
    let ct = call(
        &app,
        "POST",
        "/api/v1/contracts",
        Some(&dev),
        Some(json!({
            "title": "防自审测试合同",
            "counterparty": "某客户",
            "kind": "sales",
            "currency": "CNY",
            "amount_minor": 100_000,
            "owner_id": dev_id,
            "submit": true
        })),
    )
    .await;
    assert_eq!(ct.status, StatusCode::CREATED, "{:?}", ct.json);
    let ctid = id(&ct);
    let bad_ct = call(
        &app,
        "POST",
        &format!("/api/v1/contracts/{ctid}/decide"),
        Some(&admin),
        Some(json!({ "action": "forward", "to_user": dev_id, "note": "加签给负责人" })),
    )
    .await;
    assert_eq!(
        bad_ct.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:?}",
        bad_ct.json
    );

    // Single-step route where the sole designated approver submits their own claim:
    // MUST NOT auto-approve; an independent admin must substitute for that step.
    let single_rt = call(
        &app,
        "POST",
        "/api/v1/approval-routes",
        Some(&admin),
        Some(json!({
            "subject": "advance",
            "name": "单步指定审批人",
            "min_amount_minor": 0,
            "steps": [{ "kind": "user", "user_id": ap1_id, "label": "指定审批" }]
        })),
    )
    .await;
    assert_eq!(
        single_rt.status,
        StatusCode::CREATED,
        "{:?}",
        single_rt.json
    );

    let self_claim = call(
        &app,
        "POST",
        "/api/v1/claims",
        Some(&approver1),
        Some(json!({
            "kind": "advance",
            "title": "单步防自动通过测试",
            "justification": "测试",
            "currency": "CNY",
            "lines": [{ "category": "other", "amount_minor": 123_330 }],
            "submit": true
        })),
    )
    .await;
    assert_eq!(
        self_claim.status,
        StatusCode::CREATED,
        "{:?}",
        self_claim.json
    );
    assert_eq!(
        self_claim.json["status"], "in_approval",
        "{:?}",
        self_claim.json
    );
    assert!(
        !waiting(&self_claim).contains(&ap1_id),
        "{:?}",
        self_claim.json
    );
    assert!(!waiting(&self_claim).is_empty(), "{:?}", self_claim.json);
    let self_cid = id(&self_claim);
    let self_detail = call(
        &app,
        "GET",
        &format!("/api/v1/claims/{self_cid}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(self_detail.json["approval"]["steps"][0]["skipped"], false);
    assert_eq!(
        self_detail.json["approval"]["steps"][0]["substituted"],
        true
    );

    // If the sole admin in the org submits on a route that resolves only to themselves,
    // no non-applicant approver exists at all -> submit must be rejected (never auto-approved).
    let me_admin = call(&app, "GET", "/api/v1/me", Some(&admin), None).await;
    let admin_id = me_admin.json["user_id"]
        .as_str()
        .expect("admin id")
        .to_owned();
    let solo_rt = call(
        &app,
        "POST",
        "/api/v1/approval-routes",
        Some(&admin),
        Some(json!({
            "subject": "trip",
            "name": "仅唯一管理员",
            "min_amount_minor": 0,
            "steps": [{ "kind": "user", "user_id": admin_id }]
        })),
    )
    .await;
    assert_eq!(solo_rt.status, StatusCode::CREATED, "{:?}", solo_rt.json);
    let blocked = call(
        &app,
        "POST",
        "/api/v1/claims",
        Some(&admin),
        Some(json!({
            "kind": "trip",
            "title": "无人可审应拦截",
            "justification": "测试",
            "destination": "上海",
            "depart_on": "2026-12-10",
            "return_on": "2026-12-12",
            "currency": "CNY",
            "lines": [{ "category": "flight", "amount_minor": 50_000 }],
            "submit": true
        })),
    )
    .await;
    assert_eq!(
        blocked.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:?}",
        blocked.json
    );

    // Concurrency: approve vs applicant cancel race on the same claim — state stays consistent.
    let decide_url = format!("/api/v1/claims/{cid}/decide");
    let cancel_url = format!("/api/v1/claims/{cid}/cancel");
    let (a, b) = tokio::join!(
        call(
            &app,
            "POST",
            &decide_url,
            Some(&approver1),
            Some(json!({ "action": "approve" })),
        ),
        call(
            &app,
            "POST",
            &cancel_url,
            Some(&dev),
            Some(json!({ "note": "撤回" })),
        )
    );
    let ok_count = [a.status.is_success(), b.status.is_success()]
        .into_iter()
        .filter(|x| *x)
        .count();
    assert!(ok_count >= 1);
    let cur = call(
        &app,
        "GET",
        &format!("/api/v1/claims/{cid}"),
        Some(&admin),
        None,
    )
    .await;
    let st = cur.json["claim"]["status"].as_str().expect("status");
    if st == "cancelled" {
        assert_eq!(cur.json["approval"]["state"], "cancelled");
    } else {
        assert_eq!(st, "in_approval");
        // Finish approval and verify concurrent double pay only succeeds once.
        decide(&app, &approver2, &cid, json!({ "action": "approve" })).await;
        let pay_url = format!("/api/v1/claims/{cid}/pay");
        let (p1, p2) = tokio::join!(
            call(
                &app,
                "POST",
                &pay_url,
                Some(&admin),
                Some(json!({ "reference": "REF-1" })),
            ),
            call(
                &app,
                "POST",
                &pay_url,
                Some(&admin),
                Some(json!({ "reference": "REF-2" })),
            )
        );
        let pay_ok = [p1.status.is_success(), p2.status.is_success()]
            .into_iter()
            .filter(|x| *x)
            .count();
        assert_eq!(
            pay_ok, 1,
            "double pay must succeed once: p1={:?} p2={:?}",
            p1.status, p2.status
        );
    }
}

#[tokio::test]
async fn fx_backfill_freezes_pending_claims_without_historical_drift() {
    let Some(app) = app().await else { return };
    let (admin, dev, _dev_id) = company(&app).await;
    let (pm, pm_id) = member(&app, &admin, "项目经理").await;

    let p = call(
        &app,
        "POST",
        "/api/v1/projects",
        Some(&admin),
        Some(json!({ "key": "FXP", "name": "跨境项目", "owner_id": pm_id, "currency": "CNY" })),
    )
    .await;
    assert_eq!(p.status, StatusCode::CREATED, "{:?}", p.json);
    let pid = id(&p);

    // 1. Approve a USD $100 reimbursement BEFORE any USD/CNY exchange rate exists.
    let c1 = call(
        &app,
        "POST",
        "/api/v1/claims",
        Some(&dev),
        Some(json!({
            "kind": "reimbursement",
            "project_id": pid,
            "title": "AWS 账单",
            "justification": "测试环境",
            "currency": "USD",
            "lines": [{ "category": "software", "amount_minor": 10_000 }],
            "submit": true
        })),
    )
    .await;
    assert_eq!(c1.status, StatusCode::CREATED, "{:?}", c1.json);
    let c1_id = id(&c1);
    decide(&app, &pm, &c1_id, json!({ "action": "approve" })).await;
    let approved = decide(&app, &admin, &c1_id, json!({ "action": "approve" })).await;
    assert_eq!(approved.json["status"], "approved", "{:?}", approved.json);
    assert!(approved.json["project_amount_minor"].is_null());

    // 2. Finance FX pending list & project file both report the missing USD -> CNY rate.
    let fx_before = call(&app, "GET", "/api/v1/finance/fx", Some(&admin), None).await;
    let pending = fx_before.json["pending"].as_array().expect("pending");
    assert_eq!(pending.len(), 1, "{:?}", fx_before.json);
    assert_eq!(pending[0]["from"], "USD");
    assert_eq!(pending[0]["to"], "CNY");
    assert_eq!(pending[0]["entries"], 1);

    let pf0 = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(pf0.json["expenses"]["pending_fx"], 1);
    assert_eq!(pf0.json["expenses"]["total_minor"], 0);

    // 3. Finance enters USD -> CNY = 7.20 effective earlier: claim is frozen at ¥720.00.
    let fx1 = call(
        &app,
        "POST",
        "/api/v1/finance/fx",
        Some(&admin),
        Some(json!({
            "from_ccy": "USD",
            "to_ccy": "CNY",
            "rate": "7.20",
            "effective_date": "2026-01-01"
        })),
    )
    .await;
    assert_eq!(fx1.status, StatusCode::CREATED, "{:?}", fx1.json);
    assert_eq!(fx1.json["filled"], 1, "{:?}", fx1.json);

    let fx_after = call(&app, "GET", "/api/v1/finance/fx", Some(&admin), None).await;
    assert!(fx_after.json["pending"].as_array().expect("p").is_empty());

    let c1_after = call(
        &app,
        "GET",
        &format!("/api/v1/claims/{c1_id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(c1_after.json["claim"]["project_amount_minor"], 72_000);

    let pf1 = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(pf1.json["expenses"]["pending_fx"], 0);
    assert_eq!(pf1.json["expenses"]["total_minor"], 72_000);

    // 4. Adding a newer rate (8.00) must NOT alter the already-frozen historical claim,
    //    while a new USD $100 claim approved afterwards freezes at ¥800.00.
    let today = chrono::Utc::now().date_naive().to_string();
    let fx2 = call(
        &app,
        "POST",
        "/api/v1/finance/fx",
        Some(&admin),
        Some(json!({
            "from_ccy": "USD",
            "to_ccy": "CNY",
            "rate": "8.00",
            "effective_date": today
        })),
    )
    .await;
    assert_eq!(fx2.status, StatusCode::CREATED, "{:?}", fx2.json);
    assert_eq!(fx2.json["filled"], 0, "{:?}", fx2.json);

    let pf2 = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(pf2.json["expenses"]["total_minor"], 72_000);

    let c2 = call(
        &app,
        "POST",
        "/api/v1/claims",
        Some(&dev),
        Some(json!({
            "kind": "reimbursement",
            "project_id": pid,
            "title": "第二次云服务费",
            "justification": "测试环境",
            "currency": "USD",
            "lines": [{ "category": "software", "amount_minor": 10_000 }],
            "submit": true
        })),
    )
    .await;
    assert_eq!(c2.status, StatusCode::CREATED, "{:?}", c2.json);
    let c2_id = id(&c2);
    decide(&app, &pm, &c2_id, json!({ "action": "approve" })).await;
    decide(&app, &admin, &c2_id, json!({ "action": "approve" })).await;

    let pf3 = call(
        &app,
        "GET",
        &format!("/api/v1/projects/{pid}/file"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(pf3.json["expenses"]["total_minor"], 152_000);
}
