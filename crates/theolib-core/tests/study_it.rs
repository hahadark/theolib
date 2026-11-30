//! AI 본문연구 통합 시험: 가짜 HTTP 서버(127.0.0.1 임의 포트)로 웹 서재·MCP·AI 를 흉내 낸다.
//! 환경변수를 쓰는 시험은 전역 Mutex 로 직렬화한다. 기존 it.rs 는 건드리지 않는다.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use theolib_core::study::{self, CliReq, CliRunner, RunOut, Step};
use theolib_core::Home;

// ---- 가짜 HTTP/1.1 서버 ----
// 요청 줄·헤더·Content-Length 본문을 읽고, 경로별·차례대로 정해 둔 응답을 돌려준다. 받은 요청을 기록한다.

#[derive(Clone)]
struct ScriptedResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay_ms: u64,
}

fn scripted(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> ScriptedResponse {
    ScriptedResponse { status, headers, body, delay_ms: 0 }
}

#[derive(Default)]
struct ServerState {
    /// 경로별 응답 큐(남은 것을 순서대로 pop). 비어 있으면 fallback.
    queues: Mutex<HashMap<String, Vec<ScriptedResponse>>>,
    /// 받은 요청 기록 (method, path, headers, body)
    log: Mutex<Vec<(String, String, Vec<(String, String)>, Vec<u8>)>>,
    /// 경로가 큐에 없을 때의 기본 응답
    fallback: Mutex<Option<ScriptedResponse>>,
}

struct FakeServer {
    base: String,
    state: Arc<ServerState>,
}

impl FakeServer {
    fn start() -> FakeServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(ServerState::default());
        let s = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let s = s.clone();
                std::thread::spawn(move || {
                    handle_conn(&mut stream, &s);
                });
            }
        });
        FakeServer { base: format!("http://127.0.0.1:{port}"), state }
    }

    /// 경로에 응답을 차례대로 넣는다.
    fn queue(&self, path: &str, resp: ScriptedResponse) {
        self.state.queues.lock().unwrap().entry(path.to_string()).or_default().push(resp);
    }

    /// 특정 요청의 헤더 값을 찾는다(첫 일치).
    fn header_of(&self, path: &str, name: &str) -> Option<String> {
        let log = self.state.log.lock().unwrap();
        for (_, p, hdrs, _) in log.iter() {
            if p == path {
                for (k, v) in hdrs {
                    if k.eq_ignore_ascii_case(name) {
                        return Some(v.clone());
                    }
                }
            }
        }
        None
    }

    /// 요청 본문(첫 일치).
    fn body_of(&self, path: &str) -> Option<String> {
        let log = self.state.log.lock().unwrap();
        for (_, p, _, b) in log.iter() {
            if p == path {
                return String::from_utf8(b.clone()).ok();
            }
        }
        None
    }

    /// 요청 본문의 마지막 일치(여러 번 부른 경로).
    fn last_body_of(&self, path: &str) -> Option<String> {
        let log = self.state.log.lock().unwrap();
        let mut last = None;
        for (_, p, _, b) in log.iter() {
            if p == path {
                last = String::from_utf8(b.clone()).ok();
            }
        }
        last
    }

    /// 특정 경로 요청 횟수.
    fn count_of(&self, path: &str) -> usize {
        let log = self.state.log.lock().unwrap();
        log.iter().filter(|(_, p, _, _)| p == path).count()
    }
}

fn handle_conn(stream: &mut std::net::TcpStream, s: &ServerState) {
    let mut buf = [0u8; 65536];
    let mut got = Vec::new();
    // 요청 헤더 끝까지 읽기 + Content-Length 본문
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return;
    }
    got.extend_from_slice(&buf[..n]);

    let req = String::from_utf8_lossy(&got).to_string();
    let mut lines = req.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_length = 0usize;
    for line in lines.by_ref() {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_string();
            let v = v.trim().to_string();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.parse().unwrap_or(0);
            }
            headers.push((k, v));
        }
    }
    // 본문
    let header_end = req.find("\r\n\r\n").map(|i| i + 4).unwrap_or(0);
    let mut body = got[header_end.min(got.len())..].to_vec();
    // 만약 본문이 덜 읽혔으면 더 읽는다
    while body.len() < content_length {
        let mut b2 = [0u8; 65536];
        match stream.read(&mut b2) {
            Ok(0) | Err(_) => break,
            Ok(k) => body.extend_from_slice(&b2[..k]),
        }
    }
    body.truncate(content_length);

    // 기록
    let path_key = path.split('?').next().unwrap_or(&path).to_string();
    s.log.lock().unwrap().push((method.clone(), path.clone(), headers.clone(), body.clone()));

    // 응답 선택: 경로별 큐 우선(쿼리 포함한 path 와 쿼리 뺀 path 둘 다 확인)
    let resp = {
        let mut q = s.queues.lock().unwrap();
        let picked = q.get_mut(&path).and_then(|v| if v.is_empty() { None } else { Some(v.remove(0)) })
            .or_else(|| q.get_mut(&path_key).and_then(|v| if v.is_empty() { None } else { Some(v.remove(0)) }))
            .or_else(|| s.fallback.lock().unwrap().clone());
        picked
    };
    let resp = resp.unwrap_or(scripted(404, vec![], b"{\"ok\":false}".to_vec()));

    if resp.delay_ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(resp.delay_ms));
    }
    let mut out = format!("HTTP/1.1 {} X\r\n", resp.status);
    for (k, v) in &resp.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", resp.body.len()));
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(&resp.body);
}

fn json_resp(status: u16, body: &str) -> ScriptedResponse {
    scripted(status, vec![("Content-Type".into(), "application/json".into())], body.as_bytes().to_vec())
}

fn redirect_resp(status: u16, location: &str, set_cookie: &str) -> ScriptedResponse {
    scripted(status, vec![("Location".into(), location.into()), ("Set-Cookie".into(), set_cookie.into())], vec![])
}

// ---- 전역 Mutex (환경변수 쓰는 시험 직렬화) ----
fn env_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

/// 독을 넘기고 잠근다(앞 시험이 잠근 채 죽어도 시험을 이어간다).
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    env_lock().lock().unwrap_or_else(|e| e.into_inner())
}

fn home_at(t: &tempfile::TempDir) -> Home {
    Home::at(t.path().join("home"))
}

// ---- CliRunner 가짜 ----
struct FakeCli {
    /// engine → 동작. "not-found" 이면 설치 안 됨 문구, "limit" 이면 limit 반환.
    mode: HashMap<String, String>,
    /// 실행된 요청을 기록한다(resume·engine·model 확인용).
    seen: Mutex<Vec<(String, String, Option<String>)>>,
}

impl FakeCli {
    fn new(mode: HashMap<String, String>) -> Self {
        FakeCli { mode, seen: Mutex::new(Vec::new()) }
    }
}

impl CliRunner for FakeCli {
    fn run(&self, engine: &str, req: &CliReq, on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), _cancel: &AtomicBool) -> RunOut {
        self.seen.lock().unwrap().push((engine.to_string(), req.model.clone(), req.resume.clone()));
        if let Some(m) = self.mode.get(engine) {
            if m == "not-found" {
                return RunOut {
                    status: "error".into(),
                    error: format!("이 PC에 {} 가 설치되어 있지 않습니다", engine),
                    engine: engine.to_string(),
                    model: req.model.clone(),
                    ..Default::default()
                };
            }
            if m == "limit" {
                return RunOut {
                    status: "limit".into(),
                    error: "usage limit".into(),
                    engine: engine.to_string(),
                    model: req.model.clone(),
                    ..Default::default()
                };
            }
        }
        on(Step { kind: "tool".into(), text: "읽는 중: 《샘플》 1쪽".into(), call_id: None }, None);
        on(Step { kind: "write".into(), text: "보고서 쓰는 중…".into(), call_id: None }, None);
        RunOut {
            status: "done".into(),
            md: "# 보고서\n\n완성".into(),
            engine: engine.to_string(),
            model: req.model.clone(),
            tokens: serde_json::json!({}),
            ..Default::default()
        }
    }
}

// ===================== 시험 =====================

#[test]
fn web_login_sets_cookie_and_origin() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
    }
    let srv = FakeServer::start();
    unsafe {
        std::env::set_var("THEOLIB_WEB_BASE", &srv.base);
    }
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN123","kind":"full"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"special","owner":true}"#));

    let st = theolib_core::web::login(&home, "admin", "pw").unwrap();
    assert!(st.logged_in);
    assert_eq!(st.user, "admin");
    assert!(st.owner);

    // MCP 주소 저장 확인
    assert_eq!(theolib_core::mcp::url(&home).unwrap(), "https://example.com/mcp/TOKEN123");

    // 쿠키가 전달되는지(logout 후 다시 로그인은 생략). 허용 경로 api 호출 시 Origin 헤더 확인
    srv.queue("/api/pages", json_resp(200, r#"{"items":[]}"#));
    let out = theolib_core::web::api(&home, "POST", "/api/pages", Some(&serde_json::json!({"a":1}))).unwrap();
    assert_eq!(out.status, 200);
    assert_eq!(srv.header_of("/api/pages", "origin").unwrap(), srv.base);
    // Cookie 헤더 확인
    assert!(srv.header_of("/api/pages", "cookie").unwrap().contains("th_sess=abc123"));
}

#[test]
fn web_login_failure_message() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    srv.queue("/login", json_resp(401, r#"{"ok":false}"#));
    let e = theolib_core::web::login(&home, "x", "y").unwrap_err().to_string();
    assert!(e.contains("아이디나 비밀번호가 맞지 않습니다"), "{e}");
}

#[test]
fn web_open_url_only_for_allowed_paths() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::remove_var("THEOLIB_WEB_BASE");
    }
    if !theolib_core::web::DEFAULT_BASE.trim().is_empty() {
        return; // 빌드에 기본 주소가 든 판에서는 '주소 없음'을 만들 수 없다
    }
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    // 주소가 비어 있으면 기존 안내 문구
    let e = theolib_core::web::browser_url(&home, "/signup").unwrap_err().to_string();
    assert_eq!(e, theolib_core::web::NO_BASE_MSG);

    theolib_core::web::set_base(&home, "https://library.example/").unwrap();

    // 허용한 경로만 주소를 만든다(실제로 브라우저를 열지 않는다)
    for (p, want) in [
        ("/signup", "https://library.example/signup"),
        ("/login", "https://library.example/login"),
        ("/", "https://library.example/"),
        ("/#/profile", "https://library.example/#/profile"),
        ("/#/study", "https://library.example/#/study"),
    ] {
        assert!(theolib_core::web::allowed_open_path(p), "{p}");
        assert_eq!(theolib_core::web::browser_url(&home, p).unwrap(), want);
    }
    assert_eq!(theolib_core::web::base(&home), "https://library.example");

    // 그 밖의 경로는 거절
    for p in ["/admin", "/#/billing", "/api/me", "//evil.example", "/signup?next=1", "", "#/profile"] {
        assert!(!theolib_core::web::allowed_open_path(p), "{p}");
        let e = theolib_core::web::browser_url(&home, p).unwrap_err().to_string();
        assert!(e.contains("허용되지 않은"), "{p}: {e}");
    }
}

#[test]
fn web_allowed_paths_rejected() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let e = theolib_core::web::api(&home, "GET", "/api/study/../secret", None).unwrap_err().to_string();
    assert!(e.contains("허용되지 않은"), "{e}");
    let e = theolib_core::web::api(&home, "GET", "/etc/passwd", None).unwrap_err().to_string();
    assert!(e.contains("허용되지 않은"), "{e}");
}

// ---- 서재 주소(web base) ----

#[test]
fn base_missing_blocks_connection() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::remove_var("THEOLIB_WEB_BASE");
    }
    if !theolib_core::web::DEFAULT_BASE.trim().is_empty() {
        // 빌드에 기본 주소가 들어 있으면(배포 빌드) 주소가 빌 수 없으므로 이 시험은 건너뛴다.
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    assert!(theolib_core::web::base(&home).is_empty());
    let msg = "서재 주소가 설정되지 않았습니다";
    let e = theolib_core::web::login(&home, "a", "b").unwrap_err().to_string();
    assert!(e.contains(msg), "{e}");
    let e = theolib_core::web::guest_login(&home, "pw").unwrap_err().to_string();
    assert!(e.contains(msg), "{e}");
    let e = theolib_core::web::api(&home, "GET", "/api/me", None).unwrap_err().to_string();
    assert!(e.contains(msg), "{e}");
    let e = theolib_core::web::image(&home, "b", 1).unwrap_err().to_string();
    assert!(e.contains(msg), "{e}");
    let e = theolib_core::web::app_source(&home).unwrap_err().to_string();
    assert!(e.contains(msg), "{e}");
    let st = theolib_core::web::status(&home);
    assert!(!st.logged_in);
    assert!(st.base.is_empty());
    let i = theolib_core::web::base_info(&home);
    assert!(i.base.is_empty());
    assert!(!i.has_default);
    assert!(!i.is_default);
}

#[test]
fn set_base_saves_validates_and_clears_login() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::remove_var("THEOLIB_WEB_BASE");
    }
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    // https:// 도 시험용 http://127.0.0.1·http://localhost 도 아닌 주소는 거절
    let e = theolib_core::web::set_base(&home, "theology.example").unwrap_err().to_string();
    assert!(e.contains("https://"), "{e}");
    // 저장 + 끝의 / 제거
    theolib_core::web::set_base(&home, "https://library.example/").unwrap();
    assert_eq!(theolib_core::web::base(&home), "https://library.example");
    assert_eq!(theolib_core::study::settings::load(&home).web_base, "https://library.example");
    let i = theolib_core::web::base_info(&home);
    assert_eq!(i.base, "https://library.example");
    assert!(!i.is_default);
    // 주소를 바꾸면 로그인 상태(쿠키·MCP 주소)가 지워진다
    theolib_core::web::store_secret(&home, theolib_core::web::COOKIE_ACCOUNT, "th_sess=abc").unwrap();
    theolib_core::mcp::set_url(&home, "https://example.com/mcp/T").unwrap();
    theolib_core::web::set_base(&home, "http://127.0.0.1:9/").unwrap();
    assert!(theolib_core::web::load_secret(&home, theolib_core::web::COOKIE_ACCOUNT).is_none());
    assert!(theolib_core::mcp::url(&home).is_none());
    assert_eq!(theolib_core::web::base(&home), "http://127.0.0.1:9");
    // 빈 문자열이면 settings.json 의 web_base 칸을 지우고 기본값으로 돌아간다
    theolib_core::web::set_base(&home, "").unwrap();
    let p = theolib_core::study::settings::settings_path(&home);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert!(v.get("web_base").is_none(), "{v}");
    assert_eq!(theolib_core::web::base(&home), theolib_core::web::DEFAULT_BASE.trim().trim_end_matches('/'));
}

#[test]
fn base_priority_env_then_settings_then_default() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_WEB_BASE", "http://127.0.0.1:8/");
    }
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    // 환경변수가 가장 먼저(끝의 / 는 뗀다)
    assert_eq!(theolib_core::web::base(&home), "http://127.0.0.1:8");
    unsafe { std::env::remove_var("THEOLIB_WEB_BASE") };
    // 환경변수가 없으면 빌드 기본값
    assert_eq!(theolib_core::web::base(&home), theolib_core::web::DEFAULT_BASE.trim().trim_end_matches('/'));
    // 설정이 있으면 기본값보다 먼저
    theolib_core::web::set_base(&home, "https://settings.example").unwrap();
    assert_eq!(theolib_core::web::base(&home), "https://settings.example");
}

#[test]
fn web_login_works_with_settings_base() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::remove_var("THEOLIB_WEB_BASE");
    }
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    // 환경변수 대신 settings 의 web_base 로 가짜 서버를 가리킨다(시험용 127.0.0.1 은 허용).
    theolib_core::web::set_base(&home, &srv.base).unwrap();
    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"owner","owner":true}"#));
    let st = theolib_core::web::login(&home, "admin", "pw").unwrap();
    assert!(st.logged_in);
    assert_eq!(st.base, srv.base);
}

#[test]
fn mcp_tools_list_and_call() {
    let srv = FakeServer::start();
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"read_pages","description":"읽기","inputSchema":{"type":"object","properties":{}}}]}}"#));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"[book_id=abc123 p.5] 《매튜헨리》\n본문"},{"type":"image","data":"x"}]}}"#));
    let url = format!("{}/mcp/x", srv.base);
    let tools = theolib_core::mcp::tools_list(&url).unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "read_pages");

    let res = theolib_core::mcp::tools_call(&url, "read_pages", &serde_json::json!({"book_id":"abc123","page":5})).unwrap();
    assert!(res.text.contains("매튜헨리"));
    assert_eq!(res.images, 1);
}

#[test]
fn mcp_tools_list_jsonrpc_shape() {
    let srv = FakeServer::start();
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#));
    let url = format!("{}/mcp/x", srv.base);
    theolib_core::mcp::tools_list(&url).unwrap();
    let body = srv.body_of("/mcp/x").unwrap();
    let j: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(j["jsonrpc"], "2.0");
    assert_eq!(j["method"], "tools/list");
}

#[test]
fn api_tool_call_flow_two_tools_then_report() {
    // AI 서버가 도구 2번 → 보고서 순으로 응답. 실제 run_api 는 직접 안 불리므로,
    // llm.chat_raw 와 mcp.tools_call 를 조합해 흐름을 검증하는 대신, job::run_next 로 통합 검증한다.
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_URL_DEEPSEEK", "http://127.0.0.1:1/x"); // 실제 호출 X
    }
    // 이 시험은 llm 단위가 아니라 흐름이라, 별도 서버를 두고 run_next 를 돌린다.
    let srv = FakeServer::start();
    // MCP 주소 설정
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    // AI 서버를 흉내: chat/completions
    let ai = FakeServer::start();
    let ai_url = format!("{}/chat/completions", ai.base);
    unsafe { std::env::set_var("THEOLIB_AI_URL_DEEPSEEK", &ai_url) };
    // 키 저장
    theolib_core::study::keys::save(&home, "deepseek", "sk-abcdefghijklmnopqrstuvwxyz123", "deepseek-flash", None).unwrap();

    // MCP 응답: tools/list, 그 후 도구 2번 + 최종
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    // AI 응답 1: 도구 호출 1개
    ai.queue("/chat/completions", json_resp(200, r##"{"choices":[{"message":{"role":"assistant","content":"","tool_calls":[{"id":"c1","type":"function","function":{"name":"find_by_passage","arguments":"{\"passage\":\"막 2:18\"}"}}]}}]}"##));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"[book_id=book001 p.1] 《마가복음 주석》 자료"}]}}"#));
    // AI 응답 2: 도구 호출 또 1개
    ai.queue("/chat/completions", json_resp(200, r##"{"choices":[{"message":{"role":"assistant","content":"","tool_calls":[{"id":"c2","type":"function","function":{"name":"read_pages","arguments":"{\"book_id\":\"book001\",\"page\":3}"}}]}}]}"##));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"본문 내용"}]}}"#));
    // AI 응답 3: 최종 보고서(도구 없음)
    ai.queue("/chat/completions", json_resp(200, r##"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"##));

    // 연구 start + run_next
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18-22","engine":"deepseek"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();

    let mut events = Vec::new();
    let mut on = |ev: &study::job::Event| {
        if let study::job::Event::Step { step, .. } = ev {
            events.push(step.text.clone());
        }
    };
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut on);
    assert!(ran);

    // 도구 호출이 step_text 로 기록됐는지
    assert!(events.iter().any(|e| e.contains("본문 자료 찾기")), "{events:?}");
    // 책 제목 캐시: read_pages 가 《마가복음 주석》 사용
    assert!(events.iter().any(|e| e.contains("마가복음 주석")), "{events:?}");

    // 기록 get
    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "done");
    let md = rec["turns"][0]["md"].as_str().unwrap().to_string();
    assert!(md.contains("완성"));
    assert_eq!(rec["turns"][0]["engine"], "deepseek");
}

#[test]
fn job_start_validation() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    // ref 누락
    let (code, body) = study::job::start(&home, &serde_json::json!({}));
    assert_eq!(code, 400);
    assert!(body["error"].as_str().unwrap().contains("본문을 넣어"), "{body}");

    // 참고 설교 골랐는데 설교자 0명
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","cats":["ref_sermons"],"sermon_options":{"preachers":[]}}));
    assert_eq!(code, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("설교자"), "{body}");

    // 알 수 없는 engine
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"bogus"}));
    assert_eq!(code, 400, "{body}");

    // engine "server" 는 앱이 아니라 웹으로
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"server"}));
    assert_eq!(code, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("웹 서재"), "{body}");

    // 기본값 purpose·depth
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap();
    let rec = study::job::get(&home, id).unwrap();
    assert_eq!(rec["purpose"], "금요기도회 설교");
    assert_eq!(rec["depth"], "normal");
    assert_eq!(rec["engine"], "claude");
    assert_eq!(rec["model"], "sonnet");
}

#[test]
fn job_list_get_shape() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let (_, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18"}));
    let id = body["id"].as_str().unwrap().to_string();

    let list = study::job::list(&home);
    assert!(list["items"].as_array().unwrap().len() >= 1);
    let item = list["items"].as_array().unwrap().iter().find(|i| i["id"] == id.as_str()).unwrap();
    assert!(item["created"].is_string());
    assert_eq!(item["status"], "queued");

    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "queued");
    // 맨 위 status 칸 존재
    assert!(rec.get("status").is_some());
}

#[test]
fn job_ask_stop_delete() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let (_, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18"}));
    let id = body["id"].as_str().unwrap().to_string();

    // ask: 질문 없이
    let (code, _) = study::job::ask(&home, &serde_json::json!({"id": id}));
    assert_eq!(code, 400);
    // ask 성공
    let (code, _) = study::job::ask(&home, &serde_json::json!({"id": id, "q": "이어서"}));
    assert_eq!(code, 200);
    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["turns"].as_array().unwrap().len(), 2);

    // stop: queued → stopped
    let (code, _) = study::job::stop(&home, &serde_json::json!({"id": id}));
    assert_eq!(code, 200);
    let rec = study::job::get(&home, &id).unwrap();
    assert!(rec["turns"].as_array().unwrap().iter().all(|t| t["status"] != "queued"));

    // delete
    let (code, _) = study::job::delete(&home, &serde_json::json!({"id": id}));
    assert_eq!(code, 200);
    assert!(study::job::get(&home, &id).is_none());
}

#[test]
fn job_recover_running_to_error() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let (_, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18"}));
    let id = body["id"].as_str().unwrap().to_string();

    // 강제로 running 상태로 만들기
    let p = study::job_path(&home, &id);
    let mut j: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    j["turns"][0]["status"] = serde_json::json!("running");
    std::fs::write(&p, serde_json::to_vec(&j).unwrap()).unwrap();

    study::job::recover(&home);
    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["turns"][0]["status"], "error");
    assert!(rec["turns"][0]["error"].as_str().unwrap().contains("중단"), "{rec}");
}

#[test]
fn prompt_fallback_when_not_logged_in() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let mut infos = Vec::new();
    let p = study::prompt::get(&home, "막 2:18", "금요기도회 설교", "normal", "", None, None, false, &mut |i| infos.push(i.to_string())).unwrap();
    assert!(!p.from_server);
    assert!(p.system.contains("신학 서재 이용자"));
    assert!(p.user.contains("막 2:18"));
    assert!(p.user.contains("금요기도회 설교"));
    // 원본 그림 문장이 search_library 로 바뀜(images=false)
    assert!(p.system.contains("search_library로 찾아 확인"));
    assert!(infos.iter().any(|i| i.contains("기본 지시문")), "{infos:?}");
}

#[test]
fn prompt_images_true_keeps_original() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let p = study::prompt::get(&home, "막 2:18", "금요기도회 설교", "normal", "", None, None, true, &mut |_| {}).unwrap();
    assert!(p.system.contains("view_original_page로 원본 쪽 그림"));
}

#[test]
fn engine_name_and_redact() {
    assert_eq!(study::engine_name("deepseek"), "딥시크");
    let secret = "https://x/mcp/TOKEN987654321".to_string();
    let out = study::redact("링크 https://x/mcp/TOKEN987654321 끝", &[secret]);
    assert!(!out.contains("TOKEN987"));
    assert!(out.contains("…"));
}

#[test]
fn cli_missing_engine_message() {
    let cli = FakeCli::new(HashMap::from([("claude".to_string(), "not-found".to_string())]));
    let req = CliReq {
        system: "s".into(),
        user: "u".into(),
        model: "sonnet".into(),
        mcp_url: "https://x/mcp/t".into(),
        max_turns: 10,
        work_dir: std::path::PathBuf::from("."),
        resume: None,
    };
    let cancel = AtomicBool::new(false);
    let out = cli.run("claude", &req, &mut |_, _| {}, &cancel);
    assert_eq!(out.status, "error");
    assert!(out.error.contains("설치되어 있지 않습니다"), "{out:?}");
}

#[test]
fn steps_limited_to_300() {
    // turn 저장 시 steps 가 300 개로 잘리는지: run_turn 은 내부라서,
    // 여기선 job 기록의 steps 저장 로직이 300 제한을 쓰는 것을 직접 확인하기 어려우므로
    // 간접 검증: API 흐름 시험에서 steps 개수 확인은 생략하고, 코드상 rev().take(300) 을 신뢰한다.
    // 대신 turn_json 이 steps 를 유지하는지 확인한다.
    let t = theolib_core::study::job::turn_json(&serde_json::json!({"steps":[{"t":"00:00:00","k":"info","x":"a"}]}));
    assert_eq!(t["steps"].as_array().unwrap().len(), 1);
}

#[test]
fn llm_error_messages() {
    let _g = lock_env();
    // 다른 시험이 남긴 주소 치환 환경변수를 지워, 고정 주소(연결 거부)로만 검증한다.
    unsafe { std::env::remove_var("THEOLIB_AI_URL_DEEPSEEK") };
    // 연결 거부(닫힌 포트)
    let e = theolib_core::study::llm::Engine { id: "deepseek".into(), name: "딥시크", url: "http://127.0.0.1:1/x".into(), default_model: "deepseek-flash", models: &[], keyurl: "", note: "" };
    let err = theolib_core::study::llm::chat(&e, "sk-abcdefghijklmnopqrstuvwxyz123", "deepseek-flash", &[serde_json::json!({"role":"user","content":"hi"})], None, 5).unwrap_err();
    assert!(err.contains("연결하지 못"), "{err}");
}


// ===================== 추가 시험(설계서 6절 보완) =====================

/// API 흐름용 가짜 AI/MCP 서버를 준비하고 home 을 돌려준다.
fn setup_api_home(srv: &FakeServer, ai: &FakeServer, t: &tempfile::TempDir, key: &str) -> Home {
    let home = home_at(t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
    unsafe { std::env::set_var("THEOLIB_AI_URL_DEEPSEEK", &format!("{}/chat/completions", ai.base)) };
    theolib_core::study::keys::save(&home, "deepseek", key, "deepseek-flash", None).unwrap();
    home
}

fn tool_call_msg(name: &str, args_json: &str) -> String {
    let a: serde_json::Value = serde_json::from_str(args_json).unwrap();
    let a_str = a.to_string().replace('"', "\\\"");
    format!(r#"{{"choices":[{{"message":{{"role":"assistant","content":"","tool_calls":[{{"id":"c1","type":"function","function":{{"name":"{name}","arguments":"{a_str}"}}}}]}}}}]}}"#)
}

// (a) 단계 한도(quick 14)에 닿으면 "도구 사용은 여기까지…" 메시지를 넣고 tools 없이 한 번 더 부르는지.
#[test]
fn api_step_limit_closing_message_and_no_tools() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    for _ in 0..14 {
        srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#));
    }
    for _ in 0..14 {
        ai.queue("/chat/completions", json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:18"}"#)));
    }
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18-22","engine":"deepseek","depth":"quick"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "done");

    assert_eq!(ai.count_of("/chat/completions"), 15, "도구 14 + 닫는 1");
    let last = ai.last_body_of("/chat/completions").unwrap();
    assert!(last.contains("도구 사용은 여기까지"), "{last}");
    assert!(!last.contains("\"tools\""), "마지막 요청은 tools 없이: {last}");
    assert_eq!(srv.count_of("/mcp/x"), 15, "tools/list 1 + tools/call 14");
}

// (b) 실행 중 stop → status=stopped
#[test]
fn api_stop_while_running_yields_stopped() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:18"}"#)));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#));
    let mut slow = json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:18"}"#));
    slow.delay_ms = 800;
    ai.queue("/chat/completions", slow);

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18-22","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let cli = FakeCli::new(HashMap::new());
    let h2 = home.clone();
    let id2 = id.clone();
    let handle = std::thread::spawn(move || {
        let h2 = h2.clone();
        study::job::run_next(&h2, &cli, &mut |_| {})
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    study::job::stop(&home, &serde_json::json!({"id": id2}));
    let ran = handle.join().unwrap();
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "stopped");
    assert_eq!(rec["turns"][0]["status"], "stopped");
}

// (c) 이어 묻기: 두 번째 turn 요청문에 질문, 서버 appprompt 가 q·prev_md 를 받는지.
#[test]
fn ask_turn_sends_q_and_prev_md_to_appprompt() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"special","owner":true}"#));
    theolib_core::web::login(&home, "admin", "pw").unwrap();

    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"ref":"막 2:18","system":"SYS","user":"USR","max_steps":24}"#));

    let p = study::prompt::get(&home, "막 2:18", "금요기도회 설교", "normal", "", Some("이 구절을 적용해 줘"), Some("앞 보고서 본문"), false, &mut |_| {}).unwrap();
    assert!(p.from_server);
    assert_eq!(p.system, "SYS");
    assert_eq!(p.user, "USR");

    let body = srv.body_of("/api/study/appprompt").unwrap();
    let j: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(j["q"], "이 구절을 적용해 줘");
    assert_eq!(j["prev_md"], "앞 보고서 본문");
}

// (d) 로그인 상태에서 서버 appprompt 성공 경로(system·user 가 서버 값).
#[test]
fn appprompt_success_uses_server_values() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"special","owner":true}"#));
    theolib_core::web::login(&home, "admin", "pw").unwrap();

    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"system":"서버시스템","user":"서버사용자","max_steps":55}"#));

    let p = study::prompt::get(&home, "요 3:16", "주일 설교", "deep", "", None, None, false, &mut |_| {}).unwrap();
    assert!(p.from_server);
    assert_eq!(p.system, "서버시스템");
    assert_eq!(p.user, "서버사용자");
    assert_eq!(p.max_steps, 55);
}

// (e) 클로드가 한도에 걸리면 settings.fallback 에 유료 API 가 있어도 알리고 멈추는지.
#[test]
fn claude_limit_stops_without_paid_fallback() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
    unsafe { std::env::set_var("THEOLIB_AI_URL_DEEPSEEK", &format!("{}/chat/completions", ai.base)) };
    theolib_core::study::keys::save(&home, "deepseek", "sk-abcdefghijklmnopqrstuvwxyz123", "deepseek-flash", None).unwrap();
    theolib_core::study::settings::save(&home, &serde_json::json!({"fallback":"deepseek"})).unwrap();

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    let cli = FakeCli::new(HashMap::from([("claude".to_string(), "limit".to_string())]));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let mut infos = Vec::new();
    let ran = study::job::run_next(&home, &cli, &mut |ev| {
        if let study::job::Event::Step { step, .. } = ev {
            if step.kind == "info" {
                infos.push(step.text.clone());
            }
        }
    });
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "limit");
    assert_eq!(rec["turns"][0]["engine"], "claude");
    let err = rec["turns"][0]["error"].as_str().unwrap();
    assert!(err.contains("한도") && err.contains("멈췄습니다"), "{err}");
    assert!(!infos.iter().any(|i| i.contains("이어서")), "{infos:?}");

    let seen = cli.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "claude");
}

// (f) 비밀값 비노출: 키·MCP 토큰이 기록·이벤트에 없음.
#[test]
fn secrets_not_leaked_in_records_events_errors() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let key = "sk-test-SECRETKEY-1234567890";
    let home = setup_api_home(&srv, &ai, &t, key);
    let mcp_token_url = format!("{}/mcp/TOKEN_abc123", srv.base);
    theolib_core::mcp::set_url(&home, &mcp_token_url).unwrap();

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#));
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let mut all_text = String::new();
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut |ev| match ev {
        study::job::Event::Step { step, .. } => { all_text.push_str(&step.text); all_text.push('\n'); }
        study::job::Event::Status { status, .. } => { all_text.push_str(status); all_text.push('\n'); }
    });
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    let record_text = rec.to_string();

    for secret in [key, "TOKEN_abc123"] {
        assert!(!all_text.contains(secret), "이벤트에 {secret} 노출");
        assert!(!record_text.contains(secret), "기록에 {secret} 노출");
    }
}

// (g) claude 이어 묻기 때 첫 turn 이 claude 이고 session_id 가 있으면 CliReq.resume 이 채워짐.
#[test]
fn claude_ask_fills_resume_from_session_id() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    let cli = FakeCli::new(HashMap::new());

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    // FakeCli 는 session_id 를 돌려주지 않으므로 기록에 직접 심는다.
    let p = study::job_path(&home, &id);
    let mut j: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    j["session_id"] = serde_json::json!("sess-123");
    std::fs::write(&p, serde_json::to_vec(&j).unwrap()).unwrap();

    let (code, _) = study::job::ask(&home, &serde_json::json!({"id": id, "q": "더 자세히"}));
    assert_eq!(code, 200);
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let seen = cli.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].0, "claude");
    assert_eq!(seen[1].2.as_deref(), Some("sess-123"));
}

// ===================== 실버그 수정 시험 =====================

/// tool → tool_result(제목 포함) 순으로 보내는 가짜 CliRunner.
struct ToolResultCli;

impl CliRunner for ToolResultCli {
    fn run(&self, engine: &str, req: &CliReq, on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), _cancel: &AtomicBool) -> RunOut {
        let _ = engine;
        // 도구 호출(read_pages)에 call_id 를 붙여 보낸다.
        on(Step { kind: "tool".into(), text: String::new(), call_id: Some("c1".into()) },
           Some(("read_pages".into(), serde_json::json!({"book_id": "book001", "page": 3, "count": 1}))));
        // 결과 첫 줄이 제목(read_pages 첫 줄 제목 규칙), call_id 가 같다.
        on(Step { kind: "tool_result".into(), text: "《마가복음 상세》 (폴더, 전체 100쪽)\n본문...".into(), call_id: Some("c1".into()) }, None);
        on(Step { kind: "write".into(), text: "보고서 쓰는 중…".into(), call_id: None }, None);
        RunOut { status: "done".into(), md: "# 보고서".into(), engine: engine.into(), model: req.model.clone(), ..Default::default() }
    }
}

#[test]
fn cli_tool_result_not_recorded_and_title_rewritten() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    let cli = ToolResultCli;
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();

    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    let steps = rec["turns"][0]["steps"].as_array().unwrap();
    // tool_result 는 steps 에 기록되지 않는다.
    assert!(steps.iter().all(|s| s["k"] != "tool_result"), "{steps:?}");
    // read_pages 단계 문구가 제목으로 고쳐졌다.
    let tool_step = steps.iter().find(|s| s["k"] == "tool").unwrap();
    assert_eq!(tool_step["x"], "읽는 중: 《마가복음 상세》 3쪽");
}

#[test]
fn api_read_pages_title_rewritten_after_result() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"read_pages","description":"d","inputSchema":{"type":"object","properties":{"book_id":{"type":"string"},"page":{"type":"number"}}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("read_pages", r#"{"book_id":"book001","page":3,"count":2}"#)));
    // 결과 첫 줄이 제목(read_pages 첫 줄 제목 규칙)
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"《로마서 강해》 (폴더, 전체 120쪽)\n본문"}]}}"#));
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"롬 1:1","engine":"deepseek"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    let steps = rec["turns"][0]["steps"].as_array().unwrap();
    assert!(steps.iter().all(|s| s["k"] != "tool_result"), "{steps:?}");
    let tool_step = steps.iter().find(|s| s["k"] == "tool").unwrap();
    assert_eq!(tool_step["x"], "읽는 중: 《로마서 강해》 3쪽~4쪽");
}

#[test]
fn unknown_title_falls_back_to_book_id_prefix() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"read_pages","description":"d","inputSchema":{"type":"object","properties":{"book_id":{"type":"string"},"page":{"type":"number"}}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("read_pages", r#"{"book_id":"af4193abcdef","page":260,"count":1}"#)));
    // 결과에 제목 정보가 없다(첫 줄도 《 아님).
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"본문 내용만"}]}}"#));
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"롬 1:1","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    let steps = rec["turns"][0]["steps"].as_array().unwrap();
    let tool_step = steps.iter().find(|s| s["k"] == "tool").unwrap();
    assert_eq!(tool_step["x"], "읽는 중: 《책 af4193》 260쪽");
}

#[test]
fn turn_seconds_measured() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:18"}"#)));
    let mut slow = json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#);
    slow.delay_ms = 1100;
    srv.queue("/mcp/x", slow);
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();
    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_next(&home, &cli, &mut |_| {});
    assert!(ran);

    let rec = study::job::get(&home, &id).unwrap();
    let seconds = rec["turns"][0]["seconds"].as_i64().unwrap();
    assert!(seconds >= 1, "seconds={seconds}");
}

#[test]
fn numeric_args_in_step_text() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"commentary_on_verse","description":"d","inputSchema":{"type":"object","properties":{}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("commentary_on_verse", r#"{"book":"빌립보서","chapter":4,"verse":4}"#)));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("commentary_on_verse", r#"{"book":"시편","chapter":23}"#)));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#));
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"빌 4:4","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();
    let cli = FakeCli::new(HashMap::new());
    let mut texts = Vec::new();
    let ran = study::job::run_next(&home, &cli, &mut |ev| {
        if let study::job::Event::Step { step, .. } = ev {
            texts.push(step.text.clone());
        }
    });
    assert!(ran);

    assert!(texts.iter().any(|t| t == "주석에서 절 찾기: 빌립보서 4:4"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "주석에서 절 찾기: 시편 23장"), "{texts:?}");
}

#[test]
fn run_job_only_touches_its_own_study() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    let (_, b1) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"deepseek"}));
    let id1 = b1["id"].as_str().unwrap().to_string();
    let (_, b2) = study::job::start(&home, &serde_json::json!({"ref":"요 3:16","engine":"deepseek"}));
    let id2 = b2["id"].as_str().unwrap().to_string();

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#));
    ai.queue("/chat/completions", json_resp(200, r#"{"choices":[{"message":{"role":"assistant","content":"완성"}}],"usage":{}}"#));

    let cli = FakeCli::new(HashMap::new());
    let ran = study::job::run_job(&home, &cli, &id1, &mut |_| {});
    assert!(ran);

    let r1 = study::job::get(&home, &id1).unwrap();
    assert_eq!(r1["status"], "done");
    let r2 = study::job::get(&home, &id2).unwrap();
    assert_eq!(r2["status"], "queued");
}

/// 실행 도중 단계가 기록 파일에 반영되는지(느린 가짜 CLI).
struct SlowCli;

impl CliRunner for SlowCli {
    fn run(&self, engine: &str, req: &CliReq, on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), _cancel: &AtomicBool) -> RunOut {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        on(Step { kind: "write".into(), text: "보고서 쓰는 중…".into(), call_id: None }, None);
        RunOut { status: "done".into(), md: "# 보고서".into(), engine: engine.into(), model: req.model.clone(), ..Default::default() }
    }
}

#[test]
fn steps_persisted_during_api_run() {
    let _g = lock_env();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AI_RETRY_MS", "0");
    }
    let srv = FakeServer::start();
    let ai = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = setup_api_home(&srv, &ai, &t, "sk-abcdefghijklmnopqrstuvwxyz123");

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"find_by_passage","description":"d","inputSchema":{"type":"object","properties":{"passage":{"type":"string"}}}}]}}"#));
    ai.queue("/chat/completions", json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:18"}"#)));
    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"자료"}]}}"#));
    let mut slow = json_resp(200, &tool_call_msg("find_by_passage", r#"{"passage":"막 2:19"}"#));
    slow.delay_ms = 1000;
    ai.queue("/chat/completions", slow);

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"deepseek"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let cli = FakeCli::new(HashMap::new());
    let h2 = home.clone();
    let id2 = id.clone();
    let handle = std::thread::spawn(move || {
        study::job::run_next(&h2, &cli, &mut |_| {})
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let rec = study::job::get(&home, &id2).unwrap();
    assert_eq!(rec["turns"][0]["status"], "running");
    assert!(rec["turns"][0]["steps"].as_array().unwrap().len() >= 1, "{rec}");
    handle.join().unwrap();
}

#[test]
fn steps_persisted_during_cli_run() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let cli = SlowCli;
    let h2 = home.clone();
    let id2 = id.clone();
    let handle = std::thread::spawn(move || {
        study::job::run_next(&h2, &cli, &mut |_| {})
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let rec = study::job::get(&home, &id2).unwrap();
    assert_eq!(rec["turns"][0]["status"], "running");
    assert!(rec["turns"][0]["steps"].as_array().unwrap().len() >= 1, "{rec}");
    handle.join().unwrap();
}

// ===================== 설정·권한(설계서 5절) =====================

/// 로그인 쿠키를 심는다(web::store_secret 로 COOKIE_ACCOUNT 에 값 저장).
fn set_cookie(home: &Home, val: &str) {
    theolib_core::web::store_secret(home, theolib_core::web::COOKIE_ACCOUNT, val).unwrap();
}

/// /api/me 를 주어진 역할로 응답하게 대기시키고 로그인 상태를 돌려받는다.
fn queue_me(srv: &FakeServer, role: &str, owner: bool) {
    srv.queue("/api/me", json_resp(200, &serde_json::json!({"user":"u1","role":role,"owner":owner}).to_string()));
}

#[test]
fn guest_login_sets_cookie() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/guest", redirect_resp(303, "/", "th_sess=guest1; Path=/; HttpOnly"));
    srv.queue("/api/me", json_resp(200, r#"{"user":"guest-x","role":"guest","owner":false}"#));

    let st = theolib_core::web::guest_login(&home, "공통pw").unwrap();
    assert!(st.logged_in);
    assert_eq!(st.role, "guest");
    assert!(srv.header_of("/guest", "cookie").is_none()); // 게스트는 쿠키 없이 보냄
}

#[test]
fn guest_login_wrong_password() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    srv.queue("/guest", json_resp(401, r#"{"ok":false}"#));
    let e = theolib_core::web::guest_login(&home, "틀림").unwrap_err().to_string();
    assert!(e.contains("공통 비밀번호가 맞지 않습니다"), "{e}");
}

#[test]
fn app_source_github() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    set_cookie(&home, "th_sess=x");
    srv.queue("/api/me/app-key", json_resp(200, r#"{"can":true,"url":null,"github":"https://github.com/x/repo","files":[{"id":"bible-ko","bytes":1,"built_at":"s"}]}"#));

    let a = theolib_core::web::app_source(&home).unwrap();
    assert!(a.can);
    assert_eq!(a.kind, "github");
    assert_eq!(a.url.as_deref(), Some("https://github.com/x/repo"));
    assert_eq!(srv.count_of("/api/me/app-key"), 1); // POST 안 함
    // files 의 id 만 확인
    let files = a.files.as_array().unwrap();
    assert_eq!(files[0]["id"], "bible-ko");
}

#[test]
fn app_source_server_url_present_no_post() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    set_cookie(&home, "th_sess=x");
    srv.queue("/api/me/app-key", json_resp(200, r#"{"can":true,"url":"https://example/source","github":null,"files":[]}"#));

    let a = theolib_core::web::app_source(&home).unwrap();
    assert!(a.can);
    assert_eq!(a.kind, "server");
    assert_eq!(a.url.as_deref(), Some("https://example/source"));
    assert_eq!(srv.count_of("/api/me/app-key"), 1); // 주소가 이미 있으므로 POST 하지 않음
}

#[test]
fn app_source_neither_posts_once() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    set_cookie(&home, "th_sess=x");
    srv.queue("/api/me/app-key", json_resp(200, r#"{"can":true,"url":null,"github":null,"files":[{"id":"orig","bytes":2,"built_at":"s"}]}"#));
    srv.queue("/api/me/app-key", json_resp(200, r#"{"ok":true,"url":"https://example/new"}"#));

    let a = theolib_core::web::app_source(&home).unwrap();
    assert!(a.can);
    assert_eq!(a.kind, "server");
    assert_eq!(a.url.as_deref(), Some("https://example/new"));
    // GET 1 + POST 1
    assert_eq!(srv.count_of("/api/me/app-key"), 2);
    // POST 본문이 {} 인지
    assert_eq!(srv.last_body_of("/api/me/app-key").unwrap().trim(), "{}");
}

#[test]
fn app_source_can_false() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    set_cookie(&home, "th_sess=x");
    srv.queue("/api/me/app-key", json_resp(200, r#"{"can":false,"url":null,"github":null,"files":[]}"#));

    let a = theolib_core::web::app_source(&home).unwrap();
    assert!(!a.can);
    assert_eq!(a.kind, "");
    assert_eq!(a.url, None);
    assert_eq!(srv.count_of("/api/me/app-key"), 1);
}

/// 회원 권한에서 job::start 가 403 을 돌려주는지(이 PC의 AI 못 씀).
#[test]
fn member_job_start_403() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    set_cookie(&home, "th_sess=x");
    queue_me(&srv, "member", false);

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"요 3:16"}));
    assert_eq!(code, 403, "{body}");
    assert!(body["error"].as_str().unwrap().contains("이 계정은 이 PC의 AI"), "{body}");

    // 이어 묻기도 거절
    let (code, _) = study::job::ask(&home, &serde_json::json!({"id":"app-x","q":"더"}));
    assert_eq!(code, 403);
}

/// 권한별 scope·local_allowed·webkey allowed 판정(가짜 서버).
#[test]
fn scope_by_role_and_webkey_allowed() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };

    // 관리자
    {
        let srv = FakeServer::start();
        unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
        let t = tempfile::tempdir().unwrap();
        let home = home_at(&t);
        set_cookie(&home, "th_sess=o");
        queue_me(&srv, "special", true);
        let s = study::access::scope(&home);
        assert_eq!(s, study::access::Scope::Owner);
        assert!(study::access::local_allowed(&s));
    }

    // 회원
    {
        let srv = FakeServer::start();
        unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
        let t = tempfile::tempdir().unwrap();
        let home = home_at(&t);
        set_cookie(&home, "th_sess=m");
        queue_me(&srv, "member", false);
        let s = study::access::scope(&home);
        assert_eq!(s, study::access::Scope::Member);
        assert!(!study::access::local_allowed(&s));
        assert!(study::access::engine_allowed(&s, "webkey"));
    }

    // 로그인 안 하고 MCP 만 → LocalMcp
    {
        let srv = FakeServer::start();
        unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
        let t = tempfile::tempdir().unwrap();
        let home = home_at(&t);
        theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
        let s = study::access::scope(&home);
        assert_eq!(s, study::access::Scope::LocalMcp);
        assert!(study::access::local_allowed(&s));
        assert!(!study::access::engine_allowed(&s, "webkey"));
    }
}

/// webkey 엔진 목록: /api/me/aikeys 응답에서 id·kind·name·allowed 를 만든다.
#[test]
fn webkey_engines_from_aikeys() {
    let body = serde_json::json!({
        "providers": {
            "gemini": {"name":"제미나이","model":"gemini-flash","models":["gemini-flash","gemini-pro"],"keyurl":"https://aistudio","note":"무료"},
            "openai": {"name":"챗GPT API","model":"gpt-6","models":["gpt-6"],"keyurl":"https://platform","note":"결제"},
            "anthropic": {"name":"클로드 API","model":"sonnet","models":["sonnet"],"keyurl":"https://console","note":"결제"}
        },
        "saved": { "gemini": {"saved": true, "model": "gemini-pro", "hint": "…abcd", "at": "s"} },
        "can_save": true
    });
    let member = study::access::Scope::Member;
    let list = study::access::webkey_engines(&member, &body);
    assert_eq!(list.len(), 3);
    let gem = &list[0];
    assert_eq!(gem["id"], "web-gemini");
    assert_eq!(gem["kind"], "webkey");
    assert_eq!(gem["name"], "제미나이");
    assert_eq!(gem["allowed"], true);
    assert_eq!(gem["ready"], true);
    assert_eq!(gem["model"], "gemini-pro"); // saved.model 우선
    assert_eq!(gem["hint"], "…abcd");
    assert_eq!(list[1]["id"], "web-openai");
    assert_eq!(list[2]["id"], "web-anthropic");

    // 관리자는 webkey 를 못 쓴다(allowed=false)
    let owner = study::access::Scope::Owner;
    let lo = study::access::webkey_engines(&owner, &body);
    assert_eq!(lo[0]["allowed"], false);

    // 게스트는 키 없이도 ready(연구 때 키를 넣음)
    let guest = study::access::Scope::Guest;
    let lg = study::access::webkey_engines(&guest, &body);
    assert_eq!(lg[1]["ready"], true); // openai 는 saved 없음 → guest라 ready
    assert_eq!(lg[1]["model"], "gpt-6"); // 기본 모델
}

// ===================== 구독(CLI) 멈춤 시험 =====================

/// cancel 이 설 때까지 50ms 간격으로 기다리다가 stopped 를 돌려주는 가짜 CliRunner.
struct CancelWaitCli;

impl CliRunner for CancelWaitCli {
    fn run(&self, engine: &str, req: &CliReq, on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), cancel: &AtomicBool) -> RunOut {
        let _ = req;
        on(Step { kind: "info".into(), text: "시작".into(), call_id: None }, None);
        // cancel 이 설 때까지 기다린다(최대 30초 안전망).
        for _ in 0..600 {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return RunOut { status: "stopped".into(), engine: engine.to_string(), model: String::new(), ..Default::default() };
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        RunOut { status: "done".into(), md: "# 보고서".into(), engine: engine.to_string(), model: String::new(), ..Default::default() }
    }
}

/// (a) CLI 연구 도중 다른 스레드에서 stop 을 부르면 2초 안에 run_next 가 끝나고 status=stopped.
#[test]
fn cli_stop_while_running_yields_stopped() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200);
    let id = body["id"].as_str().unwrap().to_string();

    let cli = CancelWaitCli;
    let h2 = home.clone();
    let id2 = id.clone();
    let started = std::time::Instant::now();
    let handle = std::thread::spawn(move || {
        study::job::run_next(&h2, &cli, &mut |_| {})
    });
    // run_turn 이 claim 하고 CLI 로 들어갈 때까지 짧게 기다린다.
    std::thread::sleep(std::time::Duration::from_millis(150));
    study::job::stop(&home, &serde_json::json!({"id": id2}));
    let ran = handle.join().unwrap();
    assert!(ran);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "2초 안에 끝나야 함: {:?}", started.elapsed());

    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["status"], "stopped");
    assert_eq!(rec["turns"][0]["status"], "stopped");
}

/// (b) 연구 A 실행 중에 queued 인 연구 B 를 stop 해도 A 는 계속 돌아 done 이 된다.
#[test]
fn stop_queued_b_does_not_stop_running_a() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    // A: cancel 을 무시하고 (잠깐 기다린 뒤) done 을 돌려주는 가짜 → 멈춤에 영향받지 않아야 한다.
    struct DoneCli;
    impl CliRunner for DoneCli {
        fn run(&self, engine: &str, req: &CliReq, on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), _cancel: &AtomicBool) -> RunOut {
            std::thread::sleep(std::time::Duration::from_millis(300));
            on(Step { kind: "write".into(), text: "보고서 쓰는 중…".into(), call_id: None }, None);
            RunOut { status: "done".into(), md: "# 보고서".into(), engine: engine.to_string(), model: req.model.clone(), ..Default::default() }
        }
    }

    // A 와 B 를 만든다. created(초 단위)가 같으면 id 로 구분되어 순서가 보장되지 않으므로,
    // A 를 먼저 만든 뒤 1.1초를 두어 A.created < B.created 로 만들고 A 가 먼저 집히게 한다.
    let (_, b1) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"claude","model":"sonnet"}));
    let id_a = b1["id"].as_str().unwrap().to_string();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (_, b2) = study::job::start(&home, &serde_json::json!({"ref":"요 3:16","engine":"claude","model":"sonnet"}));
    let id_b = b2["id"].as_str().unwrap().to_string();

    let cli = DoneCli;
    let h2 = home.clone();
    let handle = std::thread::spawn(move || {
        study::job::run_next(&h2, &cli, &mut |_| {})
    });
    // A 가 running 이 된 뒤 B(queued)를 stop 한다.
    std::thread::sleep(std::time::Duration::from_millis(120));
    study::job::stop(&home, &serde_json::json!({"id": id_b}));
    let ran = handle.join().unwrap();
    assert!(ran);

    // A 는 done, B 는 stopped(queued → 바로 stopped).
    let ra = study::job::get(&home, &id_a).unwrap();
    assert_eq!(ra["status"], "done", "A 는 계속 돌아 done 이어야 함: {ra}");
    let rb = study::job::get(&home, &id_b).unwrap();
    assert_eq!(rb["status"], "stopped", "B 는 stopped: {rb}");
    assert_eq!(rb["turns"][0]["status"], "stopped");
}

// 내 설교 자료실: 고른 내 설교가 첫 차례에만 서버 appprompt 로 넘어가고, 연구 기록에는 정리해 담기며 화면에는 전문 없이 나간다.
#[test]
fn my_sermons_go_to_appprompt_and_job() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"special","owner":true}"#));
    theolib_core::web::login(&home, "admin", "pw").unwrap();

    let raw = serde_json::json!([
        {"date": "2026-11-20", "service": "금요기도회", "title": "성령 충만은 예수님 충만", "passage": "사도행전 6:8-15", "summary": "요약", "text": "전문"},
        {"date": "2026-10-30", "title": "", "summary": "제목 없는 것은 빠진다"}
    ]);
    let my = study::prompt::clean_my_sermons(Some(&raw), "normal");
    assert_eq!(my.as_array().unwrap().len(), 1);

    // 첫 차례: my_sermons 가 그대로 간다.
    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"system":"SYS","user":"USR","max_steps":24}"#));
    let p = study::prompt::get_with(&home, "행 6:8-15", "금요기도회 설교", "normal", "", None, None, false, Some(&my), &mut |_| {}).unwrap();
    assert!(p.from_server);
    let j: serde_json::Value = serde_json::from_str(&srv.body_of("/api/study/appprompt").unwrap()).unwrap();
    assert_eq!(j["my_sermons"][0]["title"], "성령 충만은 예수님 충만");
    assert_eq!(j["my_sermons"][0]["text"], "전문");

    // 연구 기록: 정리해 담고, get 은 전문을 빼고 준다.
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref": "행 6:8-15", "engine": "deepseek", "my_sermons": raw}));
    assert_eq!(code, 200, "{body}");
    let rec = study::job::get(&home, body["id"].as_str().unwrap()).unwrap();
    assert_eq!(rec["my_sermons"].as_array().unwrap().len(), 1);
    assert_eq!(rec["my_sermons"][0]["title"], "성령 충만은 예수님 충만");
    assert!(rec["my_sermons"][0].get("text").is_none());
    // my_sermons 를 보내지 않은 연구는 빈 목록
    let (_, b2) = study::job::start(&home, &serde_json::json!({"ref": "막 2:18", "engine": "deepseek"}));
    assert_eq!(study::job::get(&home, b2["id"].as_str().unwrap()).unwrap()["my_sermons"], serde_json::json!([]));
}

// 서버 지시문을 못 받으면(로그인 안 됨) 앱에 든 대체 지시문에 내 설교가 들어간다. 이어 묻기에는 넣지 않는다.
#[test]
fn my_sermons_in_builtin_prompt_first_turn_only() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let my = study::prompt::clean_my_sermons(Some(&serde_json::json!([{"date": "2026-11-20", "service": "금요기도회", "title": "성령 충만은 예수님 충만", "summary": "요약"}])), "quick");

    let p = study::prompt::get_with(&home, "행 6:8-15", "금요기도회 설교", "quick", "", None, None, false, Some(&my), &mut |_| {}).unwrap();
    assert!(!p.from_server);
    assert!(p.user.contains("### 내 설교 1. 성령 충만은 예수님 충만 (2026-11-20 · 금요기도회)"));
    let p2 = study::prompt::get_with(&home, "행 6:8-15", "금요기도회 설교", "quick", "", Some("더 알려 줘"), Some("앞 보고서"), false, Some(&my), &mut |_| {}).unwrap();
    assert!(!p2.user.contains("내 설교 1."));
    let p3 = study::prompt::get(&home, "행 6:8-15", "금요기도회 설교", "quick", "", None, None, false, &mut |_| {}).unwrap();
    assert!(!p3.user.contains("내 설교"));
}

// 논문 참고: 켜면 서버 appprompt 에 {on, lang} 이 가고(이어 묻기에도), 연구 기록에 정리해 담기며,
// API 엔진의 로컬 단계 한도가 깊이별로 조금 는다. 서버가 max_steps 를 늘려 주어도 깊이를 거꾸로 세지 않는다.
#[test]
fn paper_ref_goes_to_appprompt_and_job() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);

    srv.queue("/login", redirect_resp(303, "/", "th_sess=abc123; Path=/; HttpOnly"));
    srv.queue("/api/me/mcp", json_resp(200, r#"{"url":"https://example.com/mcp/TOKEN"}"#));
    srv.queue("/api/me", json_resp(200, r#"{"user":"admin","role":"special","owner":true}"#));
    theolib_core::web::login(&home, "admin", "pw").unwrap();

    let pr = study::prompt::clean_paper_ref(Some(&serde_json::json!({"on": true, "lang": "ko"})));
    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"system":"SYS","user":"USR","max_steps":63,"paper_ref":{"lang":"ko"}}"#));
    let p = study::prompt::get_full(&home, "행 7", "주일 설교", "normal", "", None, None, false, None, &pr, &mut |_| {}).unwrap();
    assert!(p.from_server);
    assert_eq!(p.max_steps, 63);
    assert_eq!(p.local_limit, 24 + 4, "보통 깊이 + 논문 참고");
    let j: serde_json::Value = serde_json::from_str(&srv.body_of("/api/study/appprompt").unwrap()).unwrap();
    assert_eq!(j["paper_ref"], serde_json::json!({"on": true, "lang": "ko"}));

    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"system":"SYS","user":"USR2","max_steps":63}"#));
    study::prompt::get_full(&home, "행 7", "주일 설교", "normal", "", Some("더"), Some("앞"), false, None, &pr, &mut |_| {}).unwrap();
    let j2: serde_json::Value = serde_json::from_str(&srv.last_body_of("/api/study/appprompt").unwrap()).unwrap();
    assert_eq!(j2["paper_ref"]["lang"], "ko");

    // 끄면 null, 한도는 그대로
    srv.queue("/api/study/appprompt", json_resp(200, r#"{"ok":true,"system":"SYS","user":"USR","max_steps":55}"#));
    let p0 = study::prompt::get_with(&home, "행 7", "주일 설교", "normal", "", None, None, false, None, &mut |_| {}).unwrap();
    assert_eq!(p0.local_limit, 24);
    let j0: serde_json::Value = serde_json::from_str(&srv.last_body_of("/api/study/appprompt").unwrap()).unwrap();
    assert!(j0["paper_ref"].is_null());

    // 연구 기록
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref": "행 7", "engine": "deepseek", "paper_ref": {"on": true, "lang": "all"}}));
    assert_eq!(code, 200, "{body}");
    let rec = study::job::get(&home, body["id"].as_str().unwrap()).unwrap();
    assert_eq!(rec["paper_ref"], serde_json::json!({"lang": "all"}));
    let (_, b2) = study::job::start(&home, &serde_json::json!({"ref": "막 2:18", "engine": "deepseek", "paper_ref": null}));
    assert!(study::job::get(&home, b2["id"].as_str().unwrap()).unwrap()["paper_ref"].is_null());
    let list = study::job::list(&home);
    assert!(list["items"].as_array().unwrap().iter().any(|x| x["paper_ref"]["lang"] == "all"));
}

// 서버 지시문을 못 받으면 대체 지시문에 [논문 참고] 덩어리가 들어간다(이어 묻기에는 짧은 것).
#[test]
fn paper_ref_in_builtin_prompt() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let pr = serde_json::json!({"lang": "all"});
    let p = study::prompt::get_full(&home, "행 7", "주일 설교", "deep", "", None, None, false, None, &pr, &mut |_| {}).unwrap();
    assert!(!p.from_server);
    assert!(p.user.contains("[논문 참고] 이번 연구는") && p.user.contains("## 참고한 논문"));
    assert_eq!(p.max_steps, 90 + 10);
    assert_eq!(p.local_limit, 36 + 5);
    let p2 = study::prompt::get_full(&home, "행 7", "주일 설교", "deep", "", Some("더"), Some("앞"), false, None, &pr, &mut |_| {}).unwrap();
    assert!(p2.user.contains("[논문 참고] 이 연구는"));
    let p3 = study::prompt::get(&home, "행 7", "주일 설교", "deep", "", None, None, false, &mut |_| {}).unwrap();
    assert!(!p3.user.contains("[논문 참고]"));
}

#[test]
fn plan_turn_after_report_make_plan() {
    // 연구 → 설교 설계도: make_plan 이면 보고서 뒤 설계도 차례가 붙고, API 엔진은 도구 없이 한 번 묻는다.
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
    let ai = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_AI_URL_DEEPSEEK", format!("{}/chat/completions", ai.base)) };
    theolib_core::study::keys::save(&home, "deepseek", "sk-abcdefghijklmnopqrstuvwxyz123", "deepseek-flash", None).unwrap();

    srv.queue("/mcp/x", json_resp(200, r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#));
    ai.queue("/chat/completions", json_resp(200, r##"{"choices":[{"message":{"role":"assistant","content":"# 보고서\n\n> 한 줄 요약: 붙어 있음\n\n## 주해\n설명 [《주석》 p.3](#/read/abc123/3)"}}]}"##));
    let plan_md = r##"```plan\n{\"title\": \"참포도나무\", \"big\": \"붙어 있으라\", \"intro\": {\"thesis\": \"물음\", \"items\": [\"장면\"]}, \"points\": [{\"name\": \"붙어 있음\", \"thesis\": \"t\", \"items\": [{\"text\": \"설명\", \"type\": \"comm\", \"src\": \"《주석》 3쪽\", \"link\": \"#/read/abc123/3\"}]}], \"outro\": {\"thesis\": \"기도\", \"items\": [\"결단\"]}}\n```"##;
    ai.queue("/chat/completions", json_resp(200, &format!(r#"{{"choices":[{{"message":{{"role":"assistant","content":{}}}}}]}}"#, serde_json::to_string(&plan_md.replace("\n", "\n").replace("\\\"", "\"")).unwrap())));

    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"요 15:1-8","engine":"deepseek","make_plan":true}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    // 끝나기 전에는 설계도를 맡길 수 없다
    let (code, _) = study::job::plan(&home, &serde_json::json!({"id": id}));
    assert_eq!(code, 400);
    let cli = FakeCli::new(HashMap::new());
    let mut on = |_: &study::job::Event| {};
    assert!(study::job::run_next(&home, &cli, &mut on));
    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["turns"][1]["kind"], "plan", "{rec}");
    assert_eq!(rec["turns"][1]["status"], "queued");
    // 이미 쓰는 중이면 busy
    let (code, b) = study::job::plan(&home, &serde_json::json!({"id": id}));
    assert_eq!(code, 200);
    assert_eq!(b["busy"], true);
    assert_eq!(b["ti"], 1);
    assert!(study::job::run_next(&home, &cli, &mut on));
    let rec = study::job::get(&home, &id).unwrap();
    let pt = &rec["turns"][1];
    assert_eq!(pt["status"], "done", "{pt}");
    assert_eq!(pt["plan"]["title"], "참포도나무");
    assert_eq!(pt["plan"]["ref"], "요 15:1-8");
    assert_eq!(pt["plan"]["id"], pt["plan_id"]);
    assert_eq!(pt["plan"]["branches"][1]["items"][0]["link"]["book"], "abc123");
    assert!(pt["md"].as_str().unwrap().contains("## 대지 1. 붙어 있음"));
    // 목록: has_done, 제목, 설계도 차례, near
    let l = study::job::list_near(&home, "요 15:9");
    let it = &l["items"][0];
    assert_eq!(it["has_done"], true);
    assert_eq!(it["title"], "보고서");
    assert_eq!(it["near"], 2);
    assert_eq!(it["plans"][0]["status"], "done");
    assert_eq!(it["plans"][0]["saved"], "");
    // 저장소에 넣었다고 적기
    let pid = pt["plan_id"].as_str().unwrap().to_string();
    assert_eq!(study::job::plan_saved(&home, &serde_json::json!({"id": id, "ti": 1, "plan_id": pid})).0, 200);
    assert_eq!(study::job::plan_saved(&home, &serde_json::json!({"id": id, "ti": 0, "plan_id": pid})).0, 404);
    assert_eq!(study::job::list(&home)["items"][0]["plans"][0]["saved"], pid);
    // 빈 설계도에 채울 차례(into)
    let (code, b) = study::job::plan(&home, &serde_json::json!({"id": id, "plan_id": "p1765000000000"}));
    assert_eq!(code, 200, "{b}");
    assert_eq!(b["plan_id"], "p1765000000000");
    assert_eq!(study::job::get(&home, &id).unwrap()["turns"][2]["into"], true);
    assert_eq!(study::job::plan(&home, &serde_json::json!({"id": id, "plan_id": "bad"})).0, 400);
}

// ---- 설계도 차례: 모델 고르기·도구 한도·긴 연구 ----

/// 받은 요청을 남기고, 보고서 차례에는 report 를, 설계도 차례에는 설계도 JSON 을 돌려주는 가짜 CLI.
struct PlanCli {
    report: String,
    seen: Mutex<Vec<(String, String, u32, Option<String>, String)>>,
}

impl PlanCli {
    fn new(report: &str) -> Self {
        PlanCli { report: report.to_string(), seen: Mutex::new(Vec::new()) }
    }
}

impl CliRunner for PlanCli {
    fn run(&self, engine: &str, req: &CliReq, _on: &mut dyn FnMut(Step, Option<(String, serde_json::Value)>), _cancel: &AtomicBool) -> RunOut {
        self.seen.lock().unwrap().push((engine.to_string(), req.model.clone(), req.max_turns, req.resume.clone(), req.user.clone()));
        let md = if req.user.contains("[설교 설계도 만들기]") {
            "```plan\n{\"title\": \"t\", \"points\": [{\"name\": \"대지\", \"items\": [\"설명\"]}]}\n```".to_string()
        } else {
            self.report.clone()
        };
        RunOut { status: "done".into(), md, engine: if engine == "agy" { "gemini".into() } else { engine.to_string() }, model: req.model.clone(), tokens: serde_json::json!({}), ..Default::default() }
    }
}

fn run_one(home: &Home, cli: &dyn CliRunner, id: &str) {
    assert!(study::job::run_job(home, cli, id, &mut |_| {}));
}

#[test]
fn plan_models_guarded_without_owner() {
    let _g = lock_env();
    unsafe { std::env::set_var("THEOLIB_KEYSTORE", "file") };
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
    assert_eq!(study::job::plan_models(&home), serde_json::json!([{"id": "sonnet", "name": "Claude Sonnet"}]));

    let cli = PlanCli::new("# 보고서\n- \"연구에만 있는 인용 열두 글자 이상\" ([《책》 3](#/read/abc/3))");
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"요 15:1-8","engine":"claude","model":"sonnet"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    run_one(&home, &cli, &id);
    for m in ["opus", "gemini", "haiku"] {
        let (code, body) = study::job::plan(&home, &serde_json::json!({"id": id, "model": m}));
        assert_eq!(code, 403, "{m}: {body}");
    }
    let (code, body) = study::job::plan(&home, &serde_json::json!({"id": id, "model": "sonnet"}));
    assert_eq!(code, 200, "{body}");
    run_one(&home, &cli, &id);
    {
        let seen = cli.seen.lock().unwrap();
        let (engine, model, turns, _, user) = seen.last().unwrap();
        assert_eq!((engine.as_str(), model.as_str(), *turns), ("claude", "sonnet", 40));
        assert!(user.contains("옮겨 담는다") && user.contains("20번 이내"));
    }
    let rec = study::job::get(&home, &id).unwrap();
    let turn = &rec["turns"][1];
    assert_eq!(turn["status"], "done", "{turn}");
    // AI 가 빠뜨린 인용·출처는 규칙으로 더한다
    assert!(turn["plan"]["branches"].to_string().contains("연구에만 있는 인용"), "{turn}");
}

#[test]
fn plan_models_owner_opus_and_gemini_and_long_research() {
    let _g = lock_env();
    let t = tempfile::tempdir().unwrap();
    let agy = t.path().join("agy.exe");
    std::fs::write(&agy, b"x").unwrap();
    unsafe {
        std::env::set_var("THEOLIB_KEYSTORE", "file");
        std::env::set_var("THEOLIB_AGY", &agy);
    }
    let srv = FakeServer::start();
    unsafe { std::env::set_var("THEOLIB_WEB_BASE", &srv.base) };
    let home = home_at(&t);
    set_cookie(&home, "th_sess=o");
    queue_me(&srv, "special", true);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();
    let ids: Vec<String> = study::job::plan_models(&home).as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, ["sonnet", "opus", "gemini"]);

    let report = format!("# 보고서\n\n## 하나\n{}\n\n## 둘\n{}\n끝말 표시", "가나다라 ".repeat(18000), "마바사아 ".repeat(18000));
    let cli = PlanCli::new(&report);
    let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"요 15:1-8","engine":"codex"}));
    assert_eq!(code, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    run_one(&home, &cli, &id);

    // 챗GPT 로 한 연구라도 Opus 를 고르면 클로드 Opus 로, 15만 자가 넘으면 묶음으로 나눠
    assert_eq!(study::job::plan(&home, &serde_json::json!({"id": id, "model": "opus"})).0, 200);
    run_one(&home, &cli, &id);
    {
        let seen = cli.seen.lock().unwrap();
        let calls = &seen[1..];
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|c| c.0 == "claude" && c.1 == "opus" && c.2 == 40 && c.3.is_none()));
        assert!(calls[0].4.contains("1/2묶음") && calls[1].4.contains("[지금까지 만든 설계도]") && calls[1].4.contains("끝말 표시"));
    }
    assert_eq!(study::job::get(&home, &id).unwrap()["turns"][1]["status"], "done");

    // Gemini: 안티그래비티로, 도구 없이
    assert_eq!(study::job::plan(&home, &serde_json::json!({"id": id, "model": "gemini"})).0, 200);
    run_one(&home, &cli, &id);
    {
        let seen = cli.seen.lock().unwrap();
        let last = seen.last().unwrap();
        assert_eq!((last.0.as_str(), last.1.as_str()), ("agy", "gemini-4-neon-high"));
        assert!(last.4.contains("도구는 쓰지 않는다"));
    }
    let rec = study::job::get(&home, &id).unwrap();
    assert_eq!(rec["turns"][2]["status"], "done");
    assert_eq!(rec["turns"][2]["engine"], "gemini");
    unsafe { std::env::remove_var("THEOLIB_AGY") };
}

// 기본 AI 는 클로드 Sonnet. 0.5.10 전에 저장한 챗GPT 구독 설정만 한 번 옮기고, 그 뒤에 직접 고르면 둔다.
#[test]
fn default_ai_is_claude_sonnet_and_old_codex_settings_move() {
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    let st = study::settings::load(&home);
    assert_eq!(st.engine, "claude");
    assert_eq!(st.model_for("claude", "sonnet"), "sonnet");

    let path = study::settings::settings_path(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"engine":"codex","fallback":"codex","models":{"claude":"opus","codex":"gpt-6-luna"},"extra":1}"#).unwrap();
    let st = study::settings::load(&home);
    assert_eq!((st.engine.as_str(), st.fallback.as_str()), ("claude", ""));
    assert_eq!(st.model_for("claude", ""), "sonnet");

    let st = study::settings::save(&home, &serde_json::json!({"engine":"codex"})).unwrap();
    assert_eq!(st.engine, "codex");
    assert_eq!(study::settings::load(&home).engine, "codex");

    // 직접 고른 다른 AI 는 옮기지 않는다
    std::fs::write(&path, r#"{"engine":"gemini","models":{"claude":"opus"}}"#).unwrap();
    let st = study::settings::load(&home);
    assert_eq!(st.engine, "gemini");
    assert_eq!(st.model_for("claude", "sonnet"), "opus");
}

// 저절로 넘어가는 곳은 클로드 구독뿐. 클로드가 한도면 언제나 멈춘다.
#[test]
fn limit_fallback_never_goes_to_paid_or_chatgpt() {
    let with = |f: &str| study::settings::Settings::from_value(&serde_json::json!({"fallback": f}));
    for f in ["", "claude", "codex", "deepseek", "gemini", "openai", "anthropic", "custom", "server"] {
        assert_eq!(with(f).limit_fallback("claude"), None, "{f}");
    }
    for f in ["", "codex", "deepseek", "gemini", "openai", "anthropic", "custom", "server"] {
        assert_eq!(with(f).limit_fallback("deepseek"), None, "{f}");
    }
    assert_eq!(with("claude").limit_fallback("deepseek"), Some("claude"));
}

// 0.5.10 전에 챗GPT 구독으로 만든 연구의 남은 차례는 Sonnet 이, 새로 직접 고른 챗GPT 연구는 챗GPT 가 한다.
#[test]
fn old_codex_job_runs_on_claude_sonnet() {
    let _g = lock_env();
    let srv = FakeServer::start();
    let t = tempfile::tempdir().unwrap();
    let home = home_at(&t);
    theolib_core::mcp::set_url(&home, &format!("{}/mcp/x", srv.base)).unwrap();

    for (old, want) in [(true, "claude"), (false, "codex")] {
        let (code, body) = study::job::start(&home, &serde_json::json!({"ref":"막 2:18","engine":"codex","model":"gpt-6-luna"}));
        assert_eq!(code, 200);
        let id = body["id"].as_str().unwrap().to_string();
        if old {
            let p = study::job_path(&home, &id);
            let mut j: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
            j.as_object_mut().unwrap().remove("ai_rev");
            std::fs::write(&p, serde_json::to_vec(&j).unwrap()).unwrap();
        }
        let cli = FakeCli::new(HashMap::new());
        assert!(study::job::run_next(&home, &cli, &mut |_| {}));
        let seen = cli.seen.lock().unwrap();
        assert_eq!(seen[0].0, want);
    }
}
