//! 로컬 서재 자료(포터블·설치판의 data 폴더)를 읽기 전용으로 제공하는 stdio MCP 서버.
//! 네트워크 연결·계정·토큰 없이 JSON-RPC 2.0(줄바꿈 구분)으로 Claude Desktop / Claude Code 등과 통신한다.

use crate::books::{self, parse_ref_range};
use crate::reader::{Reader, code_tokens, strip_tags};
use crate::{Home, search};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Write};

pub const SERVER_NAME: &str = "theolib-local";
pub const SERVER_VERSION: &str = "0.5.13";
const DEFAULT_PROTOCOL: &str = "2024-11-05";
const DEFAULT_MAX_CHARS: usize = 12_000;
const HARD_MAX_CHARS: usize = 50_000;

/// stdin/stdout 으로 MCP 서버를 실행한다. EOF 에서 정상 종료한다.
pub fn serve_stdio(home: &Home) -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve_io(home, stdin.lock(), stdout.lock())
}

/// 임의의 BufRead/Write 스트림으로 MCP 서버를 실행한다(시험용·임베딩용).
pub fn serve_io<R: BufRead, W: Write>(home: &Home, mut reader: R, mut writer: W) -> Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => handle_message(home, &msg),
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("JSON 구문 오류: {e}"))),
        };
        if let Some(r) = resp {
            serde_json::to_writer(&mut writer, &r)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// 단일 JSON-RPC 메시지를 처리한다. 알림(id 없음)이면 None 을 돌려준다.
pub fn handle_message(home: &Home, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    // JSON-RPC 알림(id 없음)에는 응답하지 않는다.
    let id = id?;

    if method.is_empty() {
        return Some(rpc_error(id, -32600, "잘못된 요청입니다(method 없음)."));
    }

    match method {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(DEFAULT_PROTOCOL);
            Some(rpc_ok(
                id,
                json!({
                    "protocolVersion": client_ver,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": "신학서재 로컬 포터블 자료(성경 번역본, 원전분해, 스트롱 원어사전, 주석, 소논문)를 오프라인·읽기 전용으로 조회합니다. 먼저 library_info 로 수록 자료를 확인하거나 search_library / read_bible / read_commentary 를 호출하세요."
                }),
            ))
        }
        "ping" => Some(rpc_ok(id, json!({}))),
        "tools/list" => Some(rpc_ok(id, json!({ "tools": tool_definitions() }))),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(rpc_error(id, -32602, "도구 이름(name)이 필요합니다."));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !is_known_tool(name) {
                return Some(rpc_error(id, -32602, &format!("알 수 없는 도구입니다: {name}")));
            }
            match dispatch_tool(home, name, &args) {
                Ok(text) => Some(rpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }),
                )),
                Err(e) => Some(rpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": format!("오류: {e}") }],
                        "isError": true
                    }),
                )),
            }
        }
        "resources/list" => Some(rpc_ok(id, json!({ "resources": [] }))),
        "prompts/list" => Some(rpc_ok(id, json!({ "prompts": [] }))),
        _ => Some(rpc_error(id, -32601, &format!("지원하지 않는 메서드입니다: {method}"))),
    }
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn is_known_tool(name: &str) -> bool {
    matches!(
        name,
        "library_info"
            | "read_bible"
            | "search_library"
            | "read_commentary"
            | "read_note"
            | "parse_verse"
            | "lookup_lexicon"
            | "list_articles"
            | "read_article"
    )
}

/// MCP `tools/list` 에 노출할 도구 명세.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "library_info",
            "description": "로컬 신학서재에 들어 있는 성경 번역본, 주석 시리즈, 소논문, 원어 사전 목록과 검색 색인 상태를 보여 줍니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "include_versions": {
                        "type": "boolean",
                        "description": "전체 번역본 ID 목록을 포함할지 여부(기본 true)"
                    }
                }
            }
        }),
        json!({
            "name": "read_bible",
            "description": "성경 본문을 읽습니다. 여러 번역본을 동시에 비교할 수 있으며 장 전체, 단일 절, 절 범위(예: 요 3:16-18)를 지원합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": {
                        "type": "string",
                        "description": "성경 구절 또는 장 (예: '요 3:16', '요 3:16-18', '창 1', 'Rom 8:1-4')"
                    },
                    "versions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "번역본 ID 목록 (생략 시 ['개역개정']). 예: ['개역개정', '새번역', 'ESV']"
                    }
                },
                "required": ["ref"]
            }
        }),
        json!({
            "name": "search_library",
            "description": "로컬 서재의 성경 본문이나 주석·소논문에서 단어나 구절을 검색합니다(FTS5 전문 색인 사용). 주석·소논문 결과의 note_id 로 read_note / read_article 을 이어 호출할 수 있습니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "검색할 단어나 구절 (예: '은혜', '하나님이 세상을', '칭의')"
                    },
                    "area": {
                        "type": "string",
                        "enum": ["bible", "comm", "all"],
                        "description": "검색 범위: bible(성경 본문), comm(주석·소논문), all(성경+주석 모두). 기본값 'comm'"
                    },
                    "versions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "성경 검색 시 대상 번역본 ID 목록 (기본 ['개역개정'])"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "최대 결과 개수 (기본 20, 최대 50)"
                    }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "read_commentary",
            "description": "특정 성경 본문(장 또는 절)에 해당하는 주석을 읽습니다. 특정 주석 시리즈로 거르거나 offset/max_chars 로 나눠 읽을 수 있습니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": {
                        "type": "string",
                        "description": "성경 본문 (예: '요 3:16', '롬 8:1', '행 24')"
                    },
                    "series": {
                        "type": "string",
                        "description": "특정 주석 시리즈 ID 또는 이름 일부로 필터링 (예: 'IVP성경주석', '카리스', 'BST', 'ESV', '매튜헨리')"
                    },
                    "offset": {
                        "type": "integer",
                        "description": "이어 읽을 시작 글자 위치 (기본 0)"
                    },
                    "max_chars": {
                        "type": "integer",
                        "description": "한 번에 반환할 최대 글자 수 (기본 12000, 최대 50000)"
                    }
                },
                "required": ["ref"]
            }
        }),
        json!({
            "name": "read_note",
            "description": "search_library 나 read_commentary 에서 얻은 note_id 로 주석 항목 하나의 전문을 쪽/구간 단위로 읽습니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note_id": {
                        "type": "integer",
                        "description": "주석 항목 ID (양수)"
                    },
                    "offset": {
                        "type": "integer",
                        "description": "읽기 시작할 글자 위치 (기본 0)"
                    },
                    "max_chars": {
                        "type": "integer",
                        "description": "한 번에 읽을 최대 글자 수 (기본 12000, 최대 50000)"
                    }
                },
                "required": ["note_id"]
            }
        }),
        json!({
            "name": "parse_verse",
            "description": "특정 성경 절의 히브리어/헬라어 원전 분해(원어, 스트롱 번호, 원형, 음역, 품사, 뜻)를 보여 줍니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": {
                        "type": "string",
                        "description": "성경 절 (예: '요 3:16', '창 1:1')"
                    }
                },
                "required": ["ref"]
            }
        }),
        json!({
            "name": "lookup_lexicon",
            "description": "스트롱 원어 번호(예: G26, H430, G3056)로 로컬 한글·영어 원어사전을 조회합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": {
                        "type": "string",
                        "description": "스트롱 번호 (예: 'G26', 'H430')"
                    }
                },
                "required": ["code"]
            }
        }),
        json!({
            "name": "list_articles",
            "description": "서재에 수록된 소논문·성경 개론 목록을 조회합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "제목·분류·출처 필터 문자열(선택)"
                    }
                }
            }
        }),
        json!({
            "name": "read_article",
            "description": "list_articles 나 search_library 에서 얻은 article_id 로 소논문 본문을 구간(쪽) 단위로 읽습니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "article_id": {
                        "type": "integer",
                        "description": "소논문 ID"
                    },
                    "offset": {
                        "type": "integer",
                        "description": "읽기 시작할 글자 위치 (기본 0)"
                    },
                    "max_chars": {
                        "type": "integer",
                        "description": "한 번에 읽을 최대 글자 수 (기본 12000, 최대 50000)"
                    }
                },
                "required": ["article_id"]
            }
        }),
    ]
}

fn dispatch_tool(home: &Home, name: &str, args: &Value) -> Result<String> {
    match name {
        "library_info" => tool_library_info(home, args),
        "read_bible" => tool_read_bible(home, args),
        "search_library" => tool_search_library(home, args),
        "read_commentary" => tool_read_commentary(home, args),
        "read_note" => tool_read_note(home, args),
        "parse_verse" => tool_parse_verse(home, args),
        "lookup_lexicon" => tool_lookup_lexicon(home, args),
        "list_articles" => tool_list_articles(home, args),
        "read_article" => tool_read_article(home, args),
        _ => anyhow::bail!("알 수 없는 도구입니다: {name}"),
    }
}

fn book_name(bk: i64) -> String {
    books::books()
        .into_iter()
        .find(|b| b.n == bk)
        .map(|b| b.name)
        .unwrap_or_else(|| format!("책#{bk}"))
}

fn clamp_chars(args: &Value) -> (usize, usize) {
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let max_chars = args
        .get("max_chars")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(200, HARD_MAX_CHARS))
        .unwrap_or(DEFAULT_MAX_CHARS);
    (offset, max_chars)
}

fn paginate_text(full: &str, offset: usize, max_chars: usize) -> String {
    let chars: Vec<char> = full.chars().collect();
    let total = chars.len();
    if total == 0 {
        return String::new();
    }
    if offset >= total {
        return format!("(요청한 위치 offset={offset} 이 전체 길이 {total}자를 넘습니다.)");
    }
    let end = (offset + max_chars).min(total);
    let mut out: String = chars[offset..end].iter().collect();
    if offset > 0 || end < total {
        out.push_str(&format!(
            "\n\n--- [총 {total}자 중 {}~{}자 표시{}]",
            offset + 1,
            end,
            if end < total { format!(" · 이어 읽으려면 offset={end} 지정") } else { " · 끝".into() }
        ));
    }
    out
}

fn str_list(args: &Value, key: &str, default_one: &str) -> Vec<String> {
    if let Some(arr) = args.get(key).and_then(|v| v.as_array()) {
        let xs: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        if !xs.is_empty() {
            return xs;
        }
    }
    if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
        let xs: Vec<String> = s
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        if !xs.is_empty() {
            return xs;
        }
    }
    vec![default_one.to_string()]
}

fn tool_library_info(home: &Home, args: &Value) -> Result<String> {
    let r = Reader::open(home)?;
    let include_versions = args.get("include_versions").and_then(|v| v.as_bool()).unwrap_or(true);
    let vers = r.versions()?;
    let comms = if r.has("comm") { r.comm_names()? } else { vec![] };
    let arts = if r.has("comm") { r.articles()? } else { vec![] };
    let stats = r.stats()?;
    let idx = search::status(home);

    let mut out = String::new();
    out.push_str(&format!("신학서재 로컬 서재 (MCP {SERVER_VERSION})\n"));
    out.push_str(&format!("데이터 경로: {}\n", home.root.display()));
    out.push_str(&format!("설치된 묶음: {}\n", r.installed().join(", ")));
    out.push_str(&format!(
        "검색 색인: {}\n",
        if idx.ready { "준비됨".into() } else { format!("미완료 ({})", idx.pending.join(", ")) }
    ));

    out.push_str(&format!("\n[주석 시리즈 ({}종)]\n", comms.len()));
    for (id, name) in &comms {
        out.push_str(&format!("- {id}: {name}\n"));
    }

    out.push_str(&format!("\n[소논문] {}편 (list_articles 로 목록 조회)\n", arts.len()));

    if let Some(lex_n) = stats.get("orig:lex") {
        out.push_str(&format!("[원어 자료] 원어사전 {lex_n}항목, 원전분해 지원\n"));
    }

    out.push_str(&format!("\n[성경 번역본 ({}종)]\n", vers.len()));
    if include_versions {
        let ids: Vec<String> = vers.iter().map(|v| format!("{}({})", v.id, v.kind)).collect();
        out.push_str(&ids.join(", "));
        out.push('\n');
    }

    Ok(out)
}

fn tool_read_bible(home: &Home, args: &Value) -> Result<String> {
    let rref = args
        .get("ref")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("ref(성경 구절, 예: '요 3:16')를 입력해 주세요."))?;

    let (bk, ch, v1, v2) = parse_ref_range(rref)
        .ok_or_else(|| anyhow::anyhow!("성경 구절을 해석하지 못했습니다: '{rref}' (예: '요 3:16', '요 3:16-18', '창 1')"))?;

    let r = Reader::open(home)?;
    let vers = str_list(args, "versions", "개역개정");
    let kinds: HashMap<String, String> = r.versions()?.into_iter().map(|v| (v.id, v.kind)).collect();
    let rows = r.chapter(bk, ch, &vers)?;

    let filtered: Vec<_> = rows
        .into_iter()
        .filter(|row| match (v1, v2) {
            (Some(a), Some(b)) => row.v >= a.min(b) && row.v <= a.max(b),
            (Some(a), None) => row.v == a,
            _ => true,
        })
        .collect();

    if filtered.is_empty() {
        anyhow::bail!("해당 본문을 찾지 못했습니다: {} {}장 (번역본: {})", book_name(bk), ch, vers.join(", "));
    }

    let bname = book_name(bk);
    let range_label = match (v1, v2) {
        (Some(a), Some(b)) => format!("{bname} {ch}:{a}-{b}"),
        (Some(a), None) => format!("{bname} {ch}:{a}"),
        _ => format!("{bname} {ch}장"),
    };

    let mut out = format!("# {range_label} ({})\n\n", vers.join(" · "));
    for row in filtered {
        if vers.len() == 1 {
            if let Some((id, t)) = row.texts.first() {
                let text = format_verse_text(kinds.get(id).map(|s| s.as_str()).unwrap_or("text"), t);
                out.push_str(&format!("{}:{} {}\n", ch, row.v, text));
            }
        } else {
            out.push_str(&format!("## {ch}:{}\n", row.v));
            for (id, t) in row.texts {
                let text = format_verse_text(kinds.get(&id).map(|s| s.as_str()).unwrap_or("text"), &t);
                out.push_str(&format!("- [{id}] {text}\n"));
            }
        }
    }
    Ok(out)
}

fn format_verse_text(kind: &str, t: &str) -> String {
    if kind == "code" {
        code_tokens(t)
            .into_iter()
            .map(|(w, c)| match c {
                Some(c) => format!("{w}<{c}>"),
                None => w,
            })
            .collect::<String>()
            .replace('\n', " ")
    } else {
        strip_tags(t).replace('\n', " ")
    }
}

fn tool_search_library(home: &Home, args: &Value) -> Result<String> {
    let q = args
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("query(검색어)를 입력해 주세요."))?;

    let area = args.get("area").and_then(|v| v.as_str()).unwrap_or("comm").trim();
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(1, 50))
        .unwrap_or(20);
    let vers = str_list(args, "versions", "개역개정");

    let mut sections: Vec<String> = Vec::new();
    let run_area = |a: &str, lim: usize| -> Result<Vec<search::Hit>> {
        search::search(home, q, a, &vers, lim)
    };

    match area {
        "bible" => {
            let hits = run_area("bible", limit)?;
            sections.push(format_hits("성경 본문", &hits));
        }
        "comm" => {
            let hits = run_area("comm", limit)?;
            sections.push(format_hits("주석·소논문", &hits));
        }
        "all" => {
            let half = (limit / 2).max(1);
            let bh = run_area("bible", half).unwrap_or_default();
            let ch = run_area("comm", limit.saturating_sub(bh.len()).max(half)).unwrap_or_default();
            sections.push(format_hits("성경 본문", &bh));
            sections.push(format_hits("주석·소논문", &ch));
        }
        other => anyhow::bail!("area 는 'bible', 'comm', 'all' 중 하나여야 합니다(입력: {other})."),
    }

    Ok(format!("검색어: \"{q}\" (범위: {area})\n\n{}", sections.join("\n\n")))
}

fn format_hits(label: &str, hits: &[search::Hit]) -> String {
    if hits.is_empty() {
        return format!("## {label} (0건)\n(결과 없음)");
    }
    let mut out = format!("## {label} ({}건)\n", hits.len());
    for (i, h) in hits.iter().enumerate() {
        let loc = if h.area == "article" {
            format!("[소논문 article_id={}] {} — {}", h.note_id, h.src, h.ref_)
        } else if h.area == "comm" {
            let bname = if h.bk > 0 { book_name(h.bk) } else { String::new() };
            let r = if h.ref_.is_empty() {
                format!("{}:{}", h.ch, h.v)
            } else {
                h.ref_.clone()
            };
            if h.note_id > 0 {
                format!("[{} | {} {} | note_id={}]", h.src, bname, r, h.note_id)
            } else {
                format!("[{} | {} {}]", h.src, bname, r)
            }
        } else {
            format!("[{} | {} {}:{}]", h.src, book_name(h.bk), h.ch, h.v)
        };
        out.push_str(&format!("{}. {} {}\n", i + 1, loc, h.snippet.replace('\n', " ")));
    }
    out
}

fn tool_read_commentary(home: &Home, args: &Value) -> Result<String> {
    let rref = args
        .get("ref")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("ref(성경 본문, 예: '요 3:16')를 입력해 주세요."))?;

    let (bk, ch, v1, _v2) = parse_ref_range(rref)
        .ok_or_else(|| anyhow::anyhow!("성경 본문을 해석하지 못했습니다: '{rref}'"))?;

    let series_filter = args
        .get("series")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let (offset, max_chars) = clamp_chars(args);
    let r = Reader::open(home)?;
    if !r.has("comm") {
        anyhow::bail!("주석 자료가 설치되어 있지 않습니다.");
    }

    let mut notes = r.comm_for(bk, ch, v1)?;
    if let Some(ref f) = series_filter {
        notes.retain(|n| n.comm.to_lowercase().contains(f) || n.comm_name.to_lowercase().contains(f));
    }

    if notes.is_empty() {
        return Ok(format!(
            "{} {} 에 해당하는 주석이 없습니다{}.",
            book_name(bk),
            match v1 {
                Some(v) => format!("{ch}:{v}"),
                None => format!("{ch}장"),
            },
            series_filter.map(|f| format!(" (시리즈 필터: {f})")).unwrap_or_default()
        ));
    }

    let mut full = String::new();
    let header_loc = match v1 {
        Some(v) => format!("{} {ch}:{v}", book_name(bk)),
        None => format!("{} {ch}장", book_name(bk)),
    };
    full.push_str(&format!("# 주석: {header_loc} (총 {}건)\n", notes.len()));
    for n in &notes {
        let id_part = if n.id > 0 { format!(" | note_id={}", n.id) } else { String::new() };
        let kind_part = if n.kind.is_empty() { String::new() } else { format!("[{}] ", n.kind) };
        let ref_part = if n.r#ref.is_empty() { String::new() } else { format!(" ({})", n.r#ref) };
        full.push_str(&format!("\n## [{}] {kind_part}{}{ref_part}{id_part}\n", n.comm_name, n.title));
        let body = if n.fmt == "html" { strip_tags(&n.body) } else { n.body.clone() };
        full.push_str(body.trim());
        full.push('\n');
    }

    Ok(paginate_text(&full, offset, max_chars))
}

fn tool_read_note(home: &Home, args: &Value) -> Result<String> {
    let id = args
        .get("note_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| anyhow::anyhow!("note_id(정수)를 입력해 주세요."))?;
    let (offset, max_chars) = clamp_chars(args);

    let r = Reader::open(home)?;
    let Some(n) = r.note_by_id(id)? else {
        anyhow::bail!("note_id={id} 주석을 찾지 못했습니다.");
    };

    let bname = if n.bk > 0 { book_name(n.bk) } else { String::new() };
    let kind_part = if n.kind.is_empty() { String::new() } else { format!("[{}] ", n.kind) };
    let header = format!(
        "# [{}] {kind_part}{} ({} {} | note_id={})\n\n",
        n.comm_name,
        n.title,
        bname,
        n.r#ref,
        n.id
    );
    let body = if n.fmt == "html" { strip_tags(&n.body) } else { n.body };
    Ok(format!("{header}{}", paginate_text(body.trim(), offset, max_chars)))
}

fn tool_parse_verse(home: &Home, args: &Value) -> Result<String> {
    let rref = args
        .get("ref")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("ref(성경 절, 예: '요 3:16')를 입력해 주세요."))?;

    let (bk, ch, v1, _) = parse_ref_range(rref)
        .ok_or_else(|| anyhow::anyhow!("성경 절을 해석하지 못했습니다: '{rref}'"))?;
    let v = v1.ok_or_else(|| anyhow::anyhow!("절 번호를 함께 입력해 주세요(예: '요 3:16')."))?;

    let r = Reader::open(home)?;
    if !r.has("orig") {
        anyhow::bail!("원어 자료가 설치되어 있지 않습니다.");
    }
    let words = r.parse(bk, ch, v)?;
    if words.is_empty() {
        return Ok(format!("{} {ch}:{v} 원전분해 자료가 없습니다.", book_name(bk)));
    }

    let mut out = format!("# 원전분해: {} {ch}:{v}\n\n", book_name(bk));
    out.push_str("순번 | 원어 | 스트롱 | 원형 | 음역 | 품사 | 뜻\n");
    out.push_str("--- | --- | --- | --- | --- | --- | ---\n");
    for w in words {
        out.push_str(&format!(
            "{} | {} | {} | {} | {} | {} | {}\n",
            w.i, w.w, w.code, w.lemma, w.tr, w.parse, w.gloss
        ));
    }
    Ok(out)
}

fn tool_lookup_lexicon(home: &Home, args: &Value) -> Result<String> {
    let code = args
        .get("code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("code(스트롱 번호, 예: 'G26', 'H430')를 입력해 주세요."))?;

    let r = Reader::open(home)?;
    if !r.has("orig") {
        anyhow::bail!("원어 사전 자료가 설치되어 있지 않습니다.");
    }
    let entries = r.lex(code)?;
    if entries.is_empty() {
        return Ok(format!("스트롱 번호 '{code}' 에 해당하는 사전 항목이 없습니다."));
    }

    let mut out = format!("# 원어사전: {code}\n");
    for e in entries {
        let dict_name = match e.dict.as_str() {
            "HebGrkKo" => "한글 원어사전",
            "HebGrkEn" => "영어 원어사전",
            other => other,
        };
        out.push_str(&format!("\n## [{dict_name}] {} {}\n", e.code, e.head));
        out.push_str(strip_tags(&e.html).trim());
        out.push('\n');
    }
    Ok(out)
}

fn tool_list_articles(home: &Home, args: &Value) -> Result<String> {
    let q = args
        .get("query")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let r = Reader::open(home)?;
    if !r.has("comm") {
        anyhow::bail!("주석·소논문 자료가 설치되어 있지 않습니다.");
    }
    let mut arts = r.articles()?;
    if let Some(ref f) = q {
        arts.retain(|a| {
            a.title.to_lowercase().contains(f)
                || a.src_name.to_lowercase().contains(f)
                || a.section.to_lowercase().contains(f)
                || a.kind.to_lowercase().contains(f)
        });
    }

    if arts.is_empty() {
        return Ok("조건에 맞는 소논문이 없습니다.".into());
    }

    let mut out = format!("# 소논문 목록 ({}편)\n\n", arts.len());
    for a in arts {
        let sec = if a.section.is_empty() { String::new() } else { format!(" · {}", a.section) };
        out.push_str(&format!(
            "- [article_id={}] [{}]{} {} ({}자)\n",
            a.id, a.src_name, sec, a.title, a.chars
        ));
    }
    Ok(out)
}

fn tool_read_article(home: &Home, args: &Value) -> Result<String> {
    let id = args
        .get("article_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| anyhow::anyhow!("article_id(정수)를 입력해 주세요."))?;
    let (offset, max_chars) = clamp_chars(args);

    let r = Reader::open(home)?;
    let meta = r.articles()?.into_iter().find(|a| a.id == id);
    let body = r.article_body(id)?;

    let header = match meta {
        Some(a) => format!("# [{}] {} (article_id={})\n\n", a.src_name, a.title, a.id),
        None => format!("# 소논문 (article_id={id})\n\n"),
    };
    Ok(format!("{header}{}", paginate_text(body.trim(), offset, max_chars)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{Declaration, FileDecl, SID, State, save_state};
    use rusqlite::Connection;
    use std::io::Cursor;
    use tempfile::TempDir;

    fn setup_fixture() -> (TempDir, Home) {
        let dir = TempDir::new().unwrap();
        let home = Home::at(dir.path().to_path_buf());
        std::fs::create_dir_all(home.source_dir(SID)).unwrap();

        // bible-ko.db
        {
            let c = Connection::open(home.db_path(SID, "bible-ko")).unwrap();
            c.execute_batch(
                "CREATE TABLE meta(k TEXT, v TEXT);
                 CREATE TABLE version(id TEXT, name TEXT, grp TEXT, ord INT, descr TEXT);
                 CREATE TABLE verse(version TEXT, book INT, chapter INT, verse INT, text TEXT);
                 INSERT INTO version VALUES('개역개정','개역개정','한글',1,'');
                 INSERT INTO verse VALUES('개역개정',43,3,16,'하나님이 세상을 이처럼 사랑하사 독생자를 주셨으니');
                 INSERT INTO verse VALUES('개역개정',43,3,17,'하나님이 그 아들을 세상에 보내신 것은');",
            )
            .unwrap();
        }
        // orig.db
        {
            let c = Connection::open(home.db_path(SID, "orig")).unwrap();
            c.execute_batch(
                "CREATE TABLE meta(k TEXT, v TEXT);
                 CREATE TABLE code_version(id TEXT, name TEXT, ord INT);
                 CREATE TABLE code_verse(version TEXT, book INT, chapter INT, verse INT, text TEXT);
                 CREATE TABLE lex(dict TEXT, code TEXT, text TEXT);
                 INSERT INTO code_version VALUES('원전분해','원전분해',1);
                 INSERT INTO code_verse VALUES('원전분해',43,3,16,'[ἠγάπησεν] (기본 <WG25> [ἀγαπάω] 아가파오)@동직설 과거 능동 3인 단수 # 사랑하사*');
                 INSERT INTO lex VALUES('HebGrkKo','G25','<b>아가파오</b>^사랑하다(하나님의 조건 없는 사랑)');",
            )
            .unwrap();
        }
        // comm.db
        {
            let c = Connection::open(home.db_path(SID, "comm")).unwrap();
            c.execute_batch(
                "CREATE TABLE meta(k TEXT, v TEXT);
                 CREATE TABLE series(id TEXT, name TEXT, kind TEXT, unit TEXT, types TEXT, ord INT, coverage TEXT, note TEXT);
                 CREATE TABLE note(id INT, series TEXT, bk INT, seq INT, ch1 INT, v1 INT, ch2 INT, v2 INT, start_key INT, end_key INT, ref TEXT, title TEXT, text TEXT, book_id TEXT, p INT);
                 CREATE TABLE article(id INT, series TEXT, section TEXT, ord INT, title TEXT, kind TEXT, text TEXT, book_id TEXT, p1 INT, p2 INT);
                 CREATE TABLE comm_verse(comm TEXT, book INT, chapter INT, verse INT, html TEXT);
                 INSERT INTO series VALUES('IVP성경주석','IVP 성경주석','lib','','',1,'{}','');
                 INSERT INTO note VALUES(101,'IVP성경주석',43,1,3,16,3,16,3016,3016,'3:16','[주해] 하나님의 사랑','요한복음 3장 16절은 복음의 핵심을 요약한다. 세상을 향한 하나님의 은혜와 사랑이 나타난다.','',0);
                 INSERT INTO article VALUES(201,'IVP성경주석','신약 개론',1,'요한복음의 신학','개론','요한복음은 말씀이 육신이 되어 우리 가운데 거하신 사건을 중심에 둔다.','',0,0);",
            )
            .unwrap();
        }

        let mk_decl = |id: &str| FileDecl {
            id: id.into(),
            url: format!("{id}.db.gz"),
            bytes: 1,
            sha256: "a".into(),
            db_bytes: 1,
            db_sha256: format!("sha-{id}"),
            schema: Value::Null,
            built_at: String::new(),
            contents: None,
            kind: String::new(),
            name: String::new(),
            grp: String::new(),
            rows: None,
            pack: String::new(),
            license: String::new(),
            notes: None,
            articles: None,
            fts: false,
            fts_ver: 0,
            default: None,
            series: String::new(),
            bk: None,
            book: String::new(),
            series_bytes: None,
        };
        let st = State {
            decl: Declaration {
                format: crate::source::FORMAT.into(),
                layout: String::new(),
                title: String::new(),
                updated: String::new(),
                note: String::new(),
                files: vec![mk_decl("bible-ko"), mk_decl("orig"), mk_decl("comm")],
                links: vec![],
            },
            installed: vec!["bible-ko".into(), "orig".into(), "comm".into()],
            origin: "test".into(),
            sources: vec![],
            hidden: vec![],
            pruned: vec![],
            items: vec![],
        };
        save_state(&home, &st).unwrap();
        let mut p = |_: &str, _: u64, _: u64| {};
        search::build_index(&home, &mut p).unwrap();
        (dir, home)
    }

    #[test]
    fn stdio_protocol_and_tools_roundtrip() {
        let (_d, home) = setup_fixture();
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}).to_string(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"library_info","arguments":{}}}).to_string(),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_bible","arguments":{"ref":"요 3:16-17"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search_library","arguments":{"query":"세상을","area":"all"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"read_commentary","arguments":{"ref":"요 3:16"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"read_note","arguments":{"note_id":101,"max_chars":200}}}).to_string(),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"parse_verse","arguments":{"ref":"요 3:16"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"lookup_lexicon","arguments":{"code":"G25"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_articles","arguments":{}}}).to_string(),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"read_article","arguments":{"article_id":201}}}).to_string(),
        ]
        .join("\n")
            + "\n";

        let mut out = Vec::new();
        serve_io(&home, Cursor::new(input.as_bytes()), &mut out).unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();

        // 알림(notifications/initialized)은 응답하지 않으므로 11개 응답.
        assert_eq!(lines.len(), 11);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], SERVER_NAME);

        let tools = lines[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 9);

        let text_of = |i: usize| lines[i]["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(text_of(2).contains("IVP 성경주석"));
        assert!(text_of(3).contains("하나님이 세상을 이처럼"));
        assert!(text_of(3).contains("3:17"));
        assert!(text_of(4).contains("요한복음 3:16"));
        assert!(text_of(4).contains("note_id=101"));
        assert!(text_of(5).contains("복음의 핵심을 요약한다"));
        assert!(text_of(6).contains("note_id=101"));
        assert!(text_of(7).contains("G25"));
        assert!(text_of(8).contains("아가파오"));
        assert!(text_of(9).contains("요한복음의 신학"));
        assert!(text_of(10).contains("말씀이 육신이 되어"));
    }

    #[test]
    fn pagination_splits_utf8_cleanly() {
        let s = "가나다라마바사아자차";
        let p1 = paginate_text(s, 0, 4);
        assert!(p1.starts_with("가나다라"));
        assert!(p1.contains("offset=4"));
        let p2 = paginate_text(s, 4, 4);
        assert!(p2.starts_with("마바사아"));
        assert!(p2.contains("offset=8"));
        let p3 = paginate_text(s, 8, 4);
        assert!(p3.starts_with("자차"));
        assert!(p3.contains("끝"));
    }
}
