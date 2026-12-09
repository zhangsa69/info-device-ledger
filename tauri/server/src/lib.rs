//! 信息类设备管理系统 —— 本地服务（Rust / axum / rusqlite）
//! 与网页版 /pc 的接口保持一致，供 Tauri 外壳加载 http://127.0.0.1:PORT/ 使用。

use axum::{
    extract::{Multipart, Path as AxPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::{FixedOffset, Utc};
use rand::Rng;
use rusqlite::{params, params_from_iter, types::Value as SqlValue, Connection};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

pub mod excel;

pub const FIELDS: &[(&str, &str, &str)] = &[
    ("type", "设备种类", "text"),
    ("arrival_date", "到货时间", "date"),
    ("code", "固资编号", "text"),
    ("goods_code", "货物编码", "text"),
    ("host_model", "电脑主机型号", "text"),
    ("host_sn", "电脑主机SN码", "text"),
    ("os_version", "系统版本号", "text"),
    ("cc_version", "控制中心版本号", "text"),
    ("monitor_model", "电脑显示器型号", "text"),
    ("monitor_sn", "显示器SN码", "text"),
    ("status", "设备状态", "enum"),
    ("dept", "领用部门", "text"),
    ("receiver", "领用人", "text"),
    ("owner", "使用人", "text"),
    ("receive_date", "领用时间", "date"),
    ("note", "备注", "text"),
    ("staff_status", "人员情况", "text"),
    ("line", "所属线路", "text"),
    ("location", "所在地点", "text"),
];

pub const STATUSES: &[&str] = &["在用", "闲置", "维修", "报废", "借出"];

pub struct App {
    pub db: Mutex<Connection>,
    pub sessions: Mutex<HashMap<String, i64>>,
    pub web: PathBuf,
}

pub fn now() -> String {
    let tz = FixedOffset::east_opt(8 * 3600).unwrap();
    Utc::now().with_timezone(&tz).format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn today() -> String {
    now()[..10].to_string()
}

fn db_init(path: &Path) -> Connection {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let conn = Connection::open(path).expect("open db");
    let mut cols = String::new();
    for (k, _, _) in FIELDS {
        if *k == "code" {
            continue;
        }
        cols.push_str(&format!("{k} TEXT DEFAULT '',\n"));
    }
    conn.execute_batch(&format!(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS devices(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            code TEXT UNIQUE NOT NULL,
            {cols}
            attrs TEXT DEFAULT '{{}}',
            created_at TEXT, created_by TEXT, updated_at TEXT, updated_by TEXT,
            deleted INTEGER DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS logs(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts TEXT NOT NULL, action TEXT NOT NULL,
            device_id INTEGER, device_code TEXT, device_name TEXT, device_sn TEXT,
            field TEXT, field_label TEXT, old_value TEXT, new_value TEXT,
            detail TEXT, operator TEXT, batch TEXT
         );
         CREATE INDEX IF NOT EXISTS idx_log_ts ON logs(ts);"
    ))
    .expect("init schema");
    conn
}

/* ---------------------------------- 工具 ---------------------------------- */

fn s(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(x) => x.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

pub fn norm_date(v: &str) -> String {
    let t = v.trim().replace(['年', '月', '/', '.'], "-").replace('日', "");
    let parts: Vec<&str> = t.split('-').filter(|x| !x.is_empty()).collect();
    if parts.len() >= 3 {
        if let (Ok(y), Ok(m), Ok(d)) = (parts[0].parse::<i32>(), parts[1].parse::<i32>(), parts[2].parse::<i32>()) {
            if (1900..2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
                return format!("{y:04}-{m:02}-{d:02}");
            }
        }
    }
    if t.len() == 8 && t.chars().all(|c| c.is_ascii_digit()) {
        return format!("{}-{}-{}", &t[..4], &t[4..6], &t[6..]);
    }
    v.trim().to_string()
}

pub fn norm_status(v: &str) -> String {
    match v.trim() {
        "使用中" | "正常" | "已领用" | "在役" | "运行" | "在线" => "在用",
        "空闲" | "未使用" | "备用" | "库存" | "未领用" => "闲置",
        "故障" | "报修" | "维修中" | "待修" | "送修" => "维修",
        "已报废" | "淘汰" | "待报废" => "报废",
        "外借" => "借出",
        other => other,
    }
    .to_string()
}

fn row_to_json(row: &rusqlite::Row) -> Value {
    use rusqlite::types::ValueRef;
    let mut m = Map::new();
    for (i, name) in row.as_ref().column_names().iter().enumerate() {
        let v = match row.get_ref(i) {
            Ok(ValueRef::Integer(n)) => Value::from(n),
            Ok(ValueRef::Real(f)) => Value::from(f),
            Ok(ValueRef::Text(t)) => Value::String(String::from_utf8_lossy(t).to_string()),
            _ => Value::String(String::new()),
        };
        m.insert(name.to_string(), v);
    }
    Value::Object(m)
}

fn cookie_token(h: &HeaderMap) -> Option<String> {
    let raw = h.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let mut kv = part.trim().splitn(2, '=');
        if kv.next() == Some("pc_sess") {
            return kv.next().map(|x| x.to_string());
        }
    }
    None
}

fn authed(app: &App, h: &HeaderMap) -> bool {
    let Some(tok) = cookie_token(h) else { return false };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    app.sessions.lock().unwrap().get(&tok).map(|exp| *exp > now).unwrap_or(false)
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"detail":"未登录"}))).into_response()
}

/* --------------------------------- 设备逻辑 -------------------------------- */

fn field_sql() -> Vec<&'static str> {
    FIELDS.iter().map(|(k, _, _)| *k).collect()
}

fn build_where(q: &HashMap<String, String>) -> (String, Vec<SqlValue>) {
    let mut w = vec!["deleted=0".to_string()];
    let mut args: Vec<SqlValue> = vec![];
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();

    let any = get("q");
    if !any.is_empty() {
        let like = format!("%{}%", any);
        let cols: Vec<String> = field_sql().iter().map(|c| format!("{c} LIKE ?")).collect();
        w.push(format!("({})", cols.join(" OR ")));
        for _ in cols {
            args.push(SqlValue::Text(like.clone()));
        }
    }
    for key in ["code", "type", "status", "dept", "owner", "receiver", "line", "location", "os_version"] {
        let v = get(key);
        if !v.is_empty() {
            w.push(format!("{key} LIKE ?"));
            args.push(SqlValue::Text(format!("%{v}%")));
        }
    }
    let sn = get("sn");
    if !sn.is_empty() {
        w.push("(host_sn LIKE ? OR monitor_sn LIKE ?)".into());
        args.push(SqlValue::Text(format!("%{sn}%")));
        args.push(SqlValue::Text(format!("%{sn}%")));
    }
    let df = if get("date_field") == "receive_date" { "receive_date" } else { "arrival_date" };
    for (k, op) in [("d1", ">="), ("d2", "<=")] {
        let v = get(k);
        if !v.is_empty() {
            w.push(format!("{df}<>'' AND {df}{op}?"));
            args.push(SqlValue::Text(v));
        }
    }
    (w.join(" AND "), args)
}

#[allow(clippy::too_many_lines)]
fn write_log(
    conn: &Connection,
    action: &str,
    operator: &str,
    device: Option<(i64, String, String, String)>, // id, code, name, sn
    field: &str,
    label: &str,
    old: &str,
    new: &str,
    detail: &str,
    batch: &str,
) {
    let (id, code, name, sn) = device.unwrap_or((0, String::new(), String::new(), String::new()));
    conn.execute(
        "INSERT INTO logs(ts,action,device_id,device_code,device_name,device_sn,field,field_label,\
         old_value,new_value,detail,operator,batch) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![now(), action, if id == 0 { None } else { Some(id) }, code, name, sn, field, label, old, new, detail, operator, batch],
    )
    .ok();
}

fn device_tuple(conn: &Connection, id: i64) -> Option<(i64, String, String, String)> {
    conn.query_row(
        "SELECT id, code, COALESCE(NULLIF(host_model,''), type, ''), COALESCE(host_sn,'') FROM devices WHERE id=?",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .ok()
}

fn apply_payload(
    conn: &Connection,
    id: i64,
    payload: &Map<String, Value>,
    src: &Map<String, Value>,
    operator: &str,
    action: &str,
    batch: &str,
    silent: bool,
) -> usize {
    let mut sets: Vec<String> = vec![];
    let mut args: Vec<SqlValue> = vec![];
    let mut changed = 0usize;

    for (key, label, kind) in FIELDS {
        let Some(v) = payload.get(*key) else { continue };
        let mut new = s(v);
        if *kind == "date" {
            new = norm_date(&new);
        } else if *kind == "enum" {
            new = norm_status(&new);
        }
        let old = src.get(*key).map(s).unwrap_or_default();
        if old == new {
            continue;
        }
        changed += 1;
        sets.push(format!("{key}=?"));
        args.push(SqlValue::Text(new.clone()));
        if !silent {
            write_log(conn, action, operator, device_tuple(conn, id), key, label, &old, &new, "", batch);
        }
    }
    if changed > 0 {
        sets.push("updated_at=?".into());
        sets.push("updated_by=?".into());
        args.push(SqlValue::Text(now()));
        args.push(SqlValue::Text(operator.to_string()));
        args.push(SqlValue::Integer(id));
        let sql = format!("UPDATE devices SET {} WHERE id=?", sets.join(","));
        conn.execute(&sql, params_from_iter(args)).ok();
    }
    changed
}

/* ---------------------------------- 路由 ---------------------------------- */

type Shared = Arc<App>;

async fn login(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let user = s(body.get("username").unwrap_or(&Value::Null));
    let pass = s(body.get("password").unwrap_or(&Value::Null));
    if user != "zhangsa" || pass != "hbjc@123" {
        return (StatusCode::UNAUTHORIZED, Json(json!({"detail":"用户名或密码错误"}))).into_response();
    }
    let token: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(40)
        .map(char::from)
        .collect();
    let exp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 + 12 * 3600;
    app.sessions.lock().unwrap().insert(token.clone(), exp);
    let mut res = Json(json!({"ok": true, "user": user})).into_response();
    let cookie = format!("pc_sess={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=43200");
    res.headers_mut().insert(header::SET_COOKIE, cookie.parse().unwrap());
    res
}

async fn logout(State(app): State<Shared>, h: HeaderMap) -> Response {
    if let Some(t) = cookie_token(&h) {
        app.sessions.lock().unwrap().remove(&t);
    }
    let mut res = Json(json!({"ok": true})).into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        "pc_sess=; Path=/; Max-Age=0".parse().unwrap(),
    );
    res
}

async fn me(State(app): State<Shared>, h: HeaderMap) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    Json(json!({"user":"zhangsa","role":"管理员"})).into_response()
}

async fn schema(State(app): State<Shared>, h: HeaderMap) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let fields: Vec<Value> = FIELDS
        .iter()
        .map(|(k, l, t)| json!({"key": k, "label": l, "type": t, "required": *k == "code"}))
        .collect();
    Json(json!({"fields": fields, "statuses": STATUSES})).into_response()
}

async fn options(State(app): State<Shared>, h: HeaderMap) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let conn = app.db.lock().unwrap();
    let distinct = |col: &str| -> Vec<String> {
        let sql = format!("SELECT DISTINCT {col} AS v FROM devices WHERE deleted=0 AND {col}<>'' ORDER BY {col}");
        let mut stmt = conn.prepare(&sql).unwrap();
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        rows
    };
    Json(json!({
        "os_version": distinct("os_version"),
        "types": distinct("type"),
        "depts": distinct("dept"),
        "locations": distinct("location"),
    }))
    .into_response()
}

async fn list_devices(State(app): State<Shared>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let page: usize = q.get("page").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let size: usize = q.get("size").and_then(|v| v.parse().ok()).unwrap_or(24).clamp(1, 200);
    let (w, args) = build_where(&q);
    let conn = app.db.lock().unwrap();

    let total: i64 = conn
        .query_row(&format!("SELECT COUNT(*) FROM devices WHERE {w}"), params_from_iter(args.clone()), |r| r.get(0))
        .unwrap_or(0);

    let sql = format!("SELECT * FROM devices WHERE {w} ORDER BY updated_at DESC LIMIT ? OFFSET ?");
    let mut a2 = args.clone();
    a2.push(SqlValue::Integer(size as i64));
    a2.push(SqlValue::Integer(((page - 1) * size) as i64));
    let mut stmt = conn.prepare(&sql).unwrap();
    let items: Vec<Value> = stmt
        .query_map(params_from_iter(a2), |row| Ok(row_to_json(row)))
        .unwrap()
        .filter_map(Result::ok)
        .collect();

    let vals = |col: &str| -> Vec<String> {
        let sql = format!("SELECT DISTINCT {col} FROM devices WHERE deleted=0 AND {col}<>'' ORDER BY 1");
        let mut st = conn.prepare(&sql).unwrap();
        st.query_map([], |r| r.get::<_, String>(0)).unwrap().filter_map(Result::ok).collect()
    };
    Json(json!({
        "total": total, "page": page, "size": size, "items": items,
        "types": vals("type"), "depts": vals("dept"), "lines": vals("line")
    }))
    .into_response()
}

async fn create_device(State(app): State<Shared>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let obj = body.as_object().cloned().unwrap_or_default();
    let code = s(obj.get("code").unwrap_or(&Value::Null));
    if code.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail":"固资编号为必填项"}))).into_response();
    }
    let conn = app.db.lock().unwrap();
    let exists: i64 = conn
        .query_row("SELECT COUNT(*) FROM devices WHERE code=?", params![code], |r| r.get(0))
        .unwrap_or(0);
    if exists > 0 {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail": format!("固资编号 {code} 已存在")}))).into_response();
    }
    conn.execute(
        "INSERT INTO devices(code,created_at,created_by,updated_at,updated_by) VALUES(?,?,?,?,?)",
        params![code, now(), "zhangsa", now(), "zhangsa"],
    )
    .ok();
    let id = conn.last_insert_rowid();
    let empty = Map::new();
    apply_payload(&conn, id, &obj, &empty, "zhangsa", "create", "", true);
    let detail: String = FIELDS
        .iter()
        .filter(|(k, _, _)| *k != "code")
        .filter_map(|(k, l, _)| {
            let v = s(obj.get(*k).unwrap_or(&Value::Null));
            if v.is_empty() { None } else { Some(format!("{l}={v}")) }
        })
        .collect::<Vec<_>>()
        .join("，");
    write_log(&conn, "create", "zhangsa", device_tuple(&conn, id), "", "", "", "", &format!("新增设备 {code}｜{detail}"), "");
    Json(json!({"ok": true, "id": id})).into_response()
}

async fn update_device(State(app): State<Shared>, h: HeaderMap, AxPath(id): AxPath<i64>, Json(body): Json<Value>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let conn = app.db.lock().unwrap();
    let mut stmt = conn.prepare("SELECT * FROM devices WHERE id=? AND deleted=0").unwrap();
    let mut rows = stmt.query(params![id]).unwrap();
    let Some(row) = rows.next().ok().flatten() else {
        return (StatusCode::NOT_FOUND, Json(json!({"detail":"设备不存在"}))).into_response();
    };
    let src = row_to_json(row).as_object().cloned().unwrap_or_default();
    let obj = body.as_object().cloned().unwrap_or_default();
    let n = apply_payload(&conn, id, &obj, &src, "zhangsa", "update", "", false);
    Json(json!({"ok": true, "changed": n})).into_response()
}

async fn delete_device(State(app): State<Shared>, h: HeaderMap, AxPath(id): AxPath<i64>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let conn = app.db.lock().unwrap();
    let Some(dev) = device_tuple(&conn, id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"detail":"设备不存在"}))).into_response();
    };
    conn.execute("UPDATE devices SET deleted=1, updated_at=?, updated_by=? WHERE id=?", params![now(), "zhangsa", id]).ok();
    write_log(&conn, "delete", "zhangsa", Some(dev.clone()), "", "", "", "", &format!("删除设备 {}", dev.1), "");
    Json(json!({"ok": true})).into_response()
}

async fn import_devices(State(app): State<Shared>, h: HeaderMap, mut mp: Multipart) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let mut file_bytes = Vec::new();
    let mut filename = String::new();
    let mut mode = "add".to_string();
    while let Ok(Some(field)) = mp.next_field().await {
        match field.name() {
            Some("file") => {
                filename = field.file_name().unwrap_or("").to_string();
                file_bytes = field.bytes().await.unwrap_or_default().to_vec();
            }
            Some("mode") => mode = field.text().await.unwrap_or_default(),
            _ => {}
        }
    }
    if file_bytes.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail":"未收到文件"}))).into_response();
    }
    let sheets = match excel::read_sheets(&file_bytes, &filename) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))).into_response(),
    };
    let batch = format!("{}-{:04x}", now().replace(['-', ':', ' '], ""), rand::thread_rng().gen::<u16>());
    let mut created = 0;
    let mut updated = 0;
    let mut unchanged = 0;
    let mut skipped = 0;
    let mut errors: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    let mut headers_used: Vec<String> = vec![];
    let conn = app.db.lock().unwrap();

    for sheet in sheets {
        for (i, (key, label)) in sheet.map.iter().enumerate() {
            if key.is_some() && headers_used.len() <= i {
                headers_used.push(label.clone());
            }
        }
        for (idx, row) in sheet.rows.iter().enumerate() {
            let line = idx + sheet.header_index + 2;
            let mut payload = Map::new();
            for (i, (key, _)) in sheet.map.iter().enumerate() {
                let Some(k) = key else { continue };
                let v = row.get(i).cloned().unwrap_or_default();
                if !v.trim().is_empty() {
                    payload.insert(k.clone(), Value::String(v));
                }
            }
            let mut code = s(payload.get("code").unwrap_or(&Value::Null));
            if code.is_empty() {
                let alt = s(payload.get("host_sn").unwrap_or(&Value::Null));
                let alt = if alt.is_empty() { s(payload.get("goods_code").unwrap_or(&Value::Null)) } else { alt };
                code = if alt.is_empty() { String::new() } else { format!("SN:{alt}") };
            }
            if code.is_empty() {
                errors.push(format!("{} 第{}行：缺少固资编号/主机SN，已跳过", sheet.name, line));
                skipped += 1;
                continue;
            }
            if seen.contains(&code) {
                errors.push(format!("{} 第{}行：固资编号 {code} 在文件内重复，已跳过", sheet.name, line));
                skipped += 1;
                continue;
            }
            seen.push(code.clone());
            payload.insert("code".into(), Value::String(code.clone()));

            let existing: Option<(i64,)> = conn
                .query_row("SELECT id FROM devices WHERE code=? AND deleted=0", params![code], |r| Ok((r.get(0)?,)))
                .ok();
            if let Some((id,)) = existing {
                if mode == "add" {
                    skipped += 1;
                    continue;
                }
                let mut stmt = conn.prepare("SELECT * FROM devices WHERE id=?").unwrap();
                let mut rows = stmt.query(params![id]).unwrap();
                if let Some(row) = rows.next().ok().flatten() {
                    let src = row_to_json(row).as_object().cloned().unwrap_or_default();
                    let n = apply_payload(&conn, id, &payload, &src, "zhangsa", "import", &batch, false);
                    if n > 0 { updated += 1 } else { unchanged += 1 }
                }
            } else {
                conn.execute(
                    "INSERT INTO devices(code,created_at,created_by,updated_at,updated_by) VALUES(?,?,?,?,?)",
                    params![code, now(), "zhangsa", now(), "zhangsa"],
                )
                .ok();
                let id = conn.last_insert_rowid();
                apply_payload(&conn, id, &payload, &Map::new(), "zhangsa", "import", &batch, true);
                write_log(&conn, "import", "zhangsa", device_tuple(&conn, id), "", "", "", "", &format!("导入新增 {code}"), &batch);
                created += 1;
            }
        }
    }
    let mode_cn = if mode == "add" { "仅新增" } else { "覆盖更新" };
    write_log(
        &conn, "import_batch", "zhangsa", None, "", "", "", "",
        &format!("导入《{filename}》[{mode_cn}]：新增 {created}，更新 {updated}，无变化 {unchanged}，跳过 {skipped}，失败 {}", errors.len()),
        &batch,
    );
    Json(json!({
        "ok": true, "batch": batch, "mode": mode, "created": created, "updated": updated,
        "unchanged": unchanged, "skipped": skipped,
        "errors": errors.iter().take(100).cloned().collect::<Vec<_>>(),
        "headers": headers_used
    }))
    .into_response()
}

async fn stats(State(app): State<Shared>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let (w, args) = build_where(&q);
    let conn = app.db.lock().unwrap();
    let one = |sql: &str, a: Vec<SqlValue>| -> i64 {
        conn.query_row(sql, params_from_iter(a), |r| r.get(0)).unwrap_or(0)
    };
    let group = |col: &str, empty: &str| -> Vec<Value> {
        let sql = format!("SELECT {col} AS name, COUNT(*) AS n FROM devices WHERE {w} GROUP BY {col} ORDER BY n DESC LIMIT 12");
        let mut st = conn.prepare(&sql).unwrap();
        st.query_map(params_from_iter(args.clone()), |r| {
            let name: String = r.get::<_, Option<String>>(0).unwrap_or(None).unwrap_or_default();
            let n: i64 = r.get(1)?;
            Ok(json!({"name": if name.is_empty() { empty.to_string() } else { name }, "n": n}))
        })
        .unwrap()
        .filter_map(Result::ok)
        .collect()
    };
    let mut by_status = Map::new();
    {
        let sql = format!("SELECT status, COUNT(*) FROM devices WHERE {w} GROUP BY status");
        let mut st = conn.prepare(&sql).unwrap();
        let rows: Vec<(String, i64)> = st
            .query_map(params_from_iter(args.clone()), |r| {
                Ok((r.get::<_, Option<String>>(0).unwrap_or(None).unwrap_or_default(), r.get(1)?))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for (k, v) in rows {
            by_status.insert(if k.is_empty() { "未填写".into() } else { k }, json!(v));
        }
    }
    let mut a2 = args.clone();
    let kpi = json!({
        "in_use": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND status='在用'"), a2.clone()),
        "idle": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND status='闲置'"), a2.clone()),
        "repair": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND status='维修'"), a2.clone()),
        "scrap": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND status='报废'"), a2.clone()),
        "unassigned": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND (receiver='' OR receiver IS NULL)"), a2.clone()),
        "no_monitor": one(&format!("SELECT COUNT(*) FROM devices WHERE {w} AND monitor_sn='' AND monitor_model=''"), a2.clone()),
    });
    a2.clear();
    Json(json!({
        "total": one(&format!("SELECT COUNT(*) FROM devices WHERE {w}"), args.clone()),
        "by_status": by_status,
        "by_type": group("type", "未填写"),
        "by_os": group("os_version", "未填写"),
        "by_dept": group("dept", "未分配"),
        "by_line": group("line", "未填写"),
        "by_location": group("location", "未填写"),
        "by_year": group("substr(arrival_date,1,4)", "—"),
        "kpi": kpi,
        "changes": one("SELECT COUNT(*) FROM logs WHERE action IN('create','update','delete','import')", vec![]),
        "today": today()
    }))
    .into_response()
}

async fn logs(State(app): State<Shared>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let page: usize = q.get("page").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let size: usize = q.get("size").and_then(|v| v.parse().ok()).unwrap_or(100).clamp(1, 500);
    let mut w = vec!["1=1".to_string()];
    let mut args: Vec<SqlValue> = vec![];
    if let Some(kw) = q.get("q").filter(|v| !v.is_empty()) {
        let like = format!("%{kw}%");
        w.push("(device_code LIKE ? OR device_sn LIKE ? OR device_name LIKE ? OR field_label LIKE ? OR detail LIKE ? OR old_value LIKE ? OR new_value LIKE ? OR operator LIKE ?)".into());
        for _ in 0..8 {
            args.push(SqlValue::Text(like.clone()));
        }
    }
    if let Some(a) = q.get("action").filter(|v| !v.is_empty()) {
        w.push("action=?".into());
        args.push(SqlValue::Text(a.clone()));
    }
    if let Some(d1) = q.get("d1").filter(|v| !v.is_empty()) {
        w.push("ts>=?".into());
        args.push(SqlValue::Text(format!("{d1} 00:00:00")));
    }
    if let Some(d2) = q.get("d2").filter(|v| !v.is_empty()) {
        w.push("ts<=?".into());
        args.push(SqlValue::Text(format!("{d2} 23:59:59")));
    }
    let conn = app.db.lock().unwrap();
    let wc = w.join(" AND ");
    let total: i64 = conn
        .query_row(&format!("SELECT COUNT(*) FROM logs WHERE {wc}"), params_from_iter(args.clone()), |r| r.get(0))
        .unwrap_or(0);
    let mut a2 = args.clone();
    a2.push(SqlValue::Integer(size as i64));
    a2.push(SqlValue::Integer(((page - 1) * size) as i64));
    let mut stmt = conn.prepare(&format!("SELECT * FROM logs WHERE {wc} ORDER BY id DESC LIMIT ? OFFSET ?")).unwrap();
    let items: Vec<Value> = stmt.query_map(params_from_iter(a2), |r| Ok(row_to_json(r))).unwrap().filter_map(Result::ok).collect();
    let mut st = conn.prepare("SELECT DISTINCT action FROM logs ORDER BY 1").unwrap();
    let actions: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().filter_map(Result::ok).collect();
    Json(json!({"total": total, "page": page, "size": size, "items": items, "actions": actions})).into_response()
}

async fn export_xlsx(State(app): State<Shared>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authed(&app, &h) {
        return unauthorized();
    }
    let (w, args) = build_where(&q);
    let conn = app.db.lock().unwrap();
    let mut stmt = conn.prepare(&format!("SELECT * FROM devices WHERE {w} ORDER BY code")).unwrap();
    let rows: Vec<Value> = stmt.query_map(params_from_iter(args), |r| Ok(row_to_json(r))).unwrap().filter_map(Result::ok).collect();
    let bytes = excel::write_xlsx(&rows).unwrap_or_default();
    let fname = format!("device-ledger-{}.xlsx", today().replace('-', ""));
    Response::builder()
        .header(header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{fname}\""))
        .body(axum::body::Body::from(bytes))
        .unwrap()
}

async fn health(State(app): State<Shared>) -> Response {
    let conn = app.db.lock().unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM devices WHERE deleted=0", [], |r| r.get(0)).unwrap_or(0);
    Json(json!({"ok": true, "devices": n, "time": now()})).into_response()
}

async fn static_file(State(app): State<Shared>, AxPath(path): AxPath<String>) -> Response {
    let base = &app.web;
    let target = base.join(&path);
    let Ok(canon) = target.canonicalize() else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !canon.starts_with(base.canonicalize().unwrap_or_default()) || !canon.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let mime = mime_guess::from_path(&canon).first_or_octet_stream();
    match std::fs::read(&canon) {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, mime.as_ref())
            .header(header::CACHE_CONTROL, "no-cache")
            .body(axum::body::Body::from(bytes))
            .unwrap(),
        Err(_) => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn index(State(app): State<Shared>) -> Response {
    match std::fs::read(app.web.join("index.html")) {
        Ok(bytes) => Html(String::from_utf8_lossy(&bytes).to_string()).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "index.html missing").into_response(),
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/static/*path", get(static_file))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/schema", get(schema))
        .route("/api/options", get(options))
        .route("/api/health", get(health))
        .route("/api/devices", get(list_devices).post(create_device))
        .route("/api/devices/:id", patch(update_device).delete(delete_device))
        .route("/api/import", post(import_devices))
        .route("/api/stats", get(stats))
        .route("/api/logs", get(logs))
        .route("/api/export.xlsx", get(export_xlsx))
        .with_state(app)
}

/// 启动本地服务，返回实际端口。调用方负责在后台线程里跑 tokio runtime。
pub fn build_app(data_dir: &Path, web_dir: PathBuf) -> Arc<App> {
    let conn = db_init(&data_dir.join("devices.db"));
    Arc::new(App { db: Mutex::new(conn), sessions: Mutex::new(HashMap::new()), web: web_dir })
}

pub async fn serve(app: Arc<App>, listener: tokio::net::TcpListener) {
    axum::serve(listener, router(app)).await.ok();
}
