//! AI 연구 → 설교 설계도 (웹 서재 scripts/study_plan.py 를 옮김, 2026-11-30).
//! 끝난 연구에 '설계도' 차례를 더해 같은 AI 로 JSON 설계도를 쓰게 하고,
//! 그 답을 설교 설계도(ui/plan.js 의 plan 모양)로 바꾼다. 저장은 화면(설계도 host)이 한다.
use regex::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;

pub const PLAN_Q: &str = "[설교 설계도 만들기]";
const MAX_ITEMS: i64 = 400;
const MAX_TEXT: usize = 4000;
const MAX_POINTS: usize = 7;
const KINDS: [&str; 9] = ["verse", "comm", "lex", "article", "page", "ai", "memo", "web", "own"];

pub const PROMPT: &str = r##"[설교 설계도 만들기]
앞에서 쓴 연구를 바탕으로 '설교 설계도'를 만든다. 설계도는 설교 차례(서론 → 대지 2~4개 → 결론)마다 쓸 자료를 놓은 뼈대다.
- 연구에 이미 있는 내용과 출처로 만든다. 꼭 필요할 때만 도구로 더 찾아 읽는다(3번 이내).
- 연구의 출처 링크를 그대로 살린다. 서재 자료(주석·책·논문)에서 온 항목은 link 에 연구에 적힌 주소(#/read/<book_id>/<쪽>)를 글자 그대로 쓰고,
  src 에 《책 제목》 쪽(논문은 저자, 「논문 제목」, 학술지 쪽)을 쓴다. 연구에 없는 주소·서지를 지어내지 않는다. 출처가 없는 내용은 link 를 비우고 type 을 "ai" 로 한다.
- 대지마다 차례로: 본문 근거(type "verse", src 는 절 표시) → 설명·주석(출처 링크) → 예화(있으면) → 적용.
- 적용은 복음 중심·관계 중심으로 쓴다. 대지마다 '적용' 항목 하나를 두고 그 sub 에 세 항목을 이 차례로 쓴다:
  "은혜: 하나님이 (그리스도 안에서) 하신 일" → "반응: 그 은혜에 대한 하나님께의 반응(믿음·회개·신뢰·순종)" → "열매: 그 반응에서 맺히는 삶의 행동".
  행동 지침만 늘어놓는 도덕주의를 피한다.
- 서론은 청중의 삶에서 본문으로 들어가는 길(물음·장면), 결론은 중심 사상을 다시 묶고 결단·기도로 맺는다.
- 항목 text 는 설교자가 바로 쓸 수 있는 문장 1~4개(인용은 원문 그대로 짧게). 한 가지에 항목 3~7개.
- 사관님이 앞에서 버튼·이어서 묻기로 밝힌 뜻(대지 무게, 적용 방향, 제목 등)이 있으면 반영한다.

[답 형식] 다른 말 없이 아래 꼴의 JSON 하나만 ```plan 블록에 쓴다. 버튼 블록(choices)은 쓰지 않는다.
```plan
{"title": "설교 제목", "ref": "설교 본문(예: 요 15:1-8)", "big": "중심 사상 한 문장",
 "intro": {"thesis": "서론이 할 일 한 문장", "items": [항목, ...]},
 "points": [{"name": "대지 제목(짧게)", "thesis": "대지 한 문장", "items": [항목, ...]}],
 "outro": {"thesis": "결론 한 문장", "items": [항목, ...]},
 "more": [더 읽어 볼 자료 항목 0~6개]}
```
항목 꼴: {"text": "내용", "type": "verse|comm|page|article|lex|ai|own", "src": "출처 표시", "link": "#/read/<book_id>/<쪽> 또는 빈 칸", "sub": [항목, ...]}  (sub 는 한 단계만)
- 블록 안은 올바른 JSON 이어야 한다(문자열 안의 줄바꿈은 \n)."##;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("plan regex"))
}

pub fn is_plan(t: &Value) -> bool {
    t.get("kind").and_then(|v| v.as_str()) == Some("plan")
}

/// 설계도 아이디가 Worker 의 PLAN_ID(p + 숫자 10~16자리) 꼴인가.
pub fn valid_id(s: &str) -> bool {
    s.len() >= 11 && s.len() <= 17 && s.starts_with('p') && s[1..].chars().all(|c| c.is_ascii_digit())
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// 설계도 아이디: 밀리초 + 두 자리. taken 에 있으면 다시.
pub fn new_id(taken: &[String]) -> String {
    let mut n = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) / 1000) % 100;
    loop {
        let v = format!("p{}{:02}", now_ms(), n);
        if !taken.iter().any(|t| *t == v) {
            return v;
        }
        n = (n + 37) % 100;
    }
}

fn strip_choices(md: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"```choices\s*\n[\s\S]*?```").replace_all(md, "").trim().to_string()
}

fn char_head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn char_tail(s: &str, n: usize) -> String {
    let c = s.chars().count();
    s.chars().skip(c.saturating_sub(n)).collect()
}

/// 앞 차례들의 글(설계도 차례는 빼고). 너무 길면 앞부분(보고서)과 끝(최근 질문)만.
pub fn context(j: &Value, upto: usize) -> String {
    let mut parts = Vec::new();
    for t in j.get("turns").and_then(|t| t.as_array()).map(|a| &a[..upto.min(a.len())]).unwrap_or(&[]) {
        let md = t.get("md").and_then(|v| v.as_str()).unwrap_or("");
        if t.get("status").and_then(|v| v.as_str()) != Some("done") || md.is_empty() || is_plan(t) {
            continue;
        }
        let md = strip_choices(md);
        match t.get("q").and_then(|v| v.as_str()) {
            Some(q) => parts.push(format!("[이어서 묻기] {q}\n\n{md}")),
            None => parts.push(md),
        }
    }
    let s = parts.join("\n\n---\n\n");
    if s.chars().count() > 40000 { format!("{}\n\n…(가운데 줄임)…\n\n{}", char_head(&s, 28000), char_tail(&s, 12000)) } else { s }
}

/// 설계도 차례의 지시문. resumed(클로드 대화 이어 가기)면 앞 연구가 대화에 있으니 다시 넣지 않는다.
pub fn build(j: &Value, ti: usize, resumed: bool) -> String {
    let g = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let head = format!("[연구] {} / {}", g("ref"), g("purpose"));
    if resumed {
        return format!("{head}\n\n{PROMPT}");
    }
    let kind = match g("mode").as_str() {
        "papers" => "논문 연구",
        "topic" => "주제 연구",
        _ => "본문 연구",
    };
    format!("{head}\n\n[앞에서 쓴 {kind}]\n{}\n\n{PROMPT}", context(j, ti))
}

// ---------------------------------------------------------------- AI 답 → 설계도

/// 문자열 안의 날 줄바꿈·탭을 이스케이프한다(파이썬 json.loads(strict=False) 처럼 받으려고).
fn loosen(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let (mut ins, mut esc) = (false, false);
    for c in s.chars() {
        if ins {
            if esc {
                esc = false;
                out.push(c);
                continue;
            }
            match c {
                '\\' => {
                    esc = true;
                    out.push(c);
                }
                '"' => {
                    ins = false;
                    out.push(c);
                }
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push(' '),
                c => out.push(c),
            }
        } else {
            if c == '"' {
                ins = true;
            }
            out.push(c);
        }
    }
    out
}

/// ```plan / ```json 블록, 없으면 맨 바깥 { … }
pub fn extract(md: &str) -> Option<serde_json::Map<String, Value>> {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static COMMA: OnceLock<Regex> = OnceLock::new();
    let mut cands: Vec<String> = Vec::new();
    if let Some(c) = re(&BLOCK, r"```(?:plan|json)?\s*\n(\{[\s\S]*?\})\s*```").captures(md) {
        cands.push(c[1].to_string());
    }
    if let (Some(a), Some(b)) = (md.find('{'), md.rfind('}')) {
        if b > a {
            cands.push(md[a..=b].to_string());
        }
    }
    for c in cands {
        let l = loosen(&c);
        let v = serde_json::from_str::<Value>(&l)
            .ok()
            .or_else(|| serde_json::from_str::<Value>(&re(&COMMA, r",\s*([}\]])").replace_all(&l, "$1")).ok());
        if let Some(Value::Object(m)) = v {
            return Some(m);
        }
    }
    None
}

/// 링크 글 → 설계도 link 칸.
pub fn link_of(s: &str) -> Value {
    static READ: OnceLock<Regex> = OnceLock::new();
    static BIB: OnceLock<Regex> = OnceLock::new();
    static STUDY: OnceLock<Regex> = OnceLock::new();
    let s = s.trim();
    if s.is_empty() {
        return Value::Null;
    }
    if let Some(m) = re(&READ, r"#/(?:read|view)/([\w-]+)/(?:p\.?\s*)?(\d+)").captures(s) {
        let page = m[2].parse::<i64>().unwrap_or(1).max(1);
        return json!({"t": "page", "book": char_head(&m[1], 40), "page": page});
    }
    if let Some(m) = re(&BIB, r"#/bible\?b=(\d+)&c=(\d+)(?:&v=(\d+))?").captures(s) {
        let n = |i: usize| m.get(i).and_then(|x| x.as_str().parse::<i64>().ok()).unwrap_or(0);
        return json!({"t": "ref", "bk": n(1), "ch": n(2), "v": n(3)});
    }
    if let Some(m) = re(&STUDY, r"#/study/([\w-]+)").captures(s) {
        return json!({"t": "study", "id": char_head(&m[1], 60)});
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        return json!({"t": "url", "url": char_head(s, 500)});
    }
    Value::Null
}

fn href_of(link: &Value) -> String {
    let g = |k: &str| link.get(k).cloned().unwrap_or(Value::Null);
    let n = |k: &str| link.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    match link.get("t").and_then(|v| v.as_str()) {
        Some("page") => format!("#/read/{}/{}", g("book").as_str().unwrap_or(""), n("page")),
        Some("ref") => format!("#/bible?b={}&c={}{}", n("bk"), n("ch"), if n("v") > 0 { format!("&v={}", n("v")) } else { String::new() }),
        Some("study") => format!("#/study/{}", g("id").as_str().unwrap_or("")),
        _ => g("url").as_str().unwrap_or("").to_string(),
    }
}

struct Ids {
    n: u64,
    base: String,
}

impl Ids {
    fn new() -> Self {
        Ids { n: 0, base: format!("{:x}", now_ms()) }
    }
    fn next(&mut self, p: &str) -> String {
        self.n += 1;
        format!("{p}{}{:x}", self.base, self.n)
    }
}

fn sv(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn item(x: &Value, ids: &mut Ids, jid: &str, budget: &mut i64, top: bool) -> Option<Value> {
    static MDLINK: OnceLock<Regex> = OnceLock::new();
    static BOLD: OnceLock<Regex> = OnceLock::new();
    let mdlink = re(&MDLINK, r"\[([^\]]+)\]\((#/[^)\s]+|https?://[^)\s]+)\)");
    let owned;
    let x = match x {
        Value::String(s) => {
            owned = json!({"text": s});
            &owned
        }
        Value::Object(_) => x,
        _ => return None,
    };
    if *budget <= 0 {
        return None;
    }
    let mut text = sv(x.get("text")).trim().to_string();
    let mut src = sv(x.get("src")).trim().to_string();
    let mut link = link_of(&sv(x.get("link")));
    // 글 안에 [이름](#/read/…) 꼴 링크가 있으면 첫 것을 출처로, 글은 이름만 남긴다
    if link.is_null() {
        if let Some(m) = mdlink.captures(&text) {
            link = link_of(&m[2]);
            if src.is_empty() {
                src = m[1].to_string();
            }
        }
    }
    text = mdlink.replace_all(&text, "$1").to_string();
    text = re(&BOLD, r"\*\*([^*]+)\*\*").replace_all(&text, "$1").trim().to_string();
    if text.is_empty() {
        return None;
    }
    let lt = link.get("t").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut kind = {
        let k = sv(x.get("type")).trim().to_string();
        if k.is_empty() { sv(x.get("kind")).trim().to_string() } else { k }
    };
    if !KINDS.contains(&kind.as_str()) {
        kind = (if lt == "page" { "page" } else if lt == "ref" { "verse" } else { "ai" }).to_string();
    }
    if ["page", "comm", "article", "lex"].contains(&kind.as_str()) && link.is_null() && src.is_empty() {
        kind = "ai".into();
    }
    if link.is_null() && (kind == "ai" || kind == "own") && !jid.is_empty() {
        link = json!({"t": "study", "id": jid});
    }
    if src.is_empty() && (kind == "ai" || kind == "own") {
        src = "AI 설계도".into();
    }
    *budget -= 1;
    let mut children = Vec::new();
    if top {
        let subs = x.get("sub").or_else(|| x.get("children")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for c in subs.iter().take(12) {
            if let Some(cc) = item(c, ids, jid, budget, false) {
                children.push(cc);
            }
        }
    }
    Some(json!({"id": ids.next("i"), "text": char_head(&text, MAX_TEXT), "src": char_head(&src, 200), "kind": kind, "link": link, "note": "", "children": children}))
}

fn branch(kind: &str, name: &str, thesis: &str, items: Option<&Value>, ids: &mut Ids, jid: &str, budget: &mut i64) -> Value {
    let mut out = Vec::new();
    for x in items.and_then(|v| v.as_array()).map(|a| a.iter().take(40).collect::<Vec<_>>()).unwrap_or_default() {
        if let Some(it) = item(x, ids, jid, budget, true) {
            out.push(it);
        }
    }
    json!({"id": ids.next("b"), "kind": kind, "name": char_head(name.trim(), 80), "thesis": char_head(thesis.trim(), 300), "items": out})
}

fn sec(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Array(a)) => json!({"thesis": "", "items": a}),
        Some(o @ Value::Object(_)) => o.clone(),
        _ => json!({}),
    }
}

fn service_of(purpose: &str) -> String {
    purpose.strip_suffix(" 설교").unwrap_or("").to_string()
}

fn passage_job(j: &Value) -> bool {
    let m = j.get("mode").and_then(|v| v.as_str()).unwrap_or("passage");
    m == "passage" || (m == "papers" && j.get("papers").and_then(|p| p.get("kind")).and_then(|v| v.as_str()) != Some("topic"))
}

/// AI 의 JSON → 설계도. 모양이 너무 어긋나면 None.
pub fn to_plan(raw: &serde_json::Map<String, Value>, j: &Value, ti: usize, plan_id: &str) -> Option<Value> {
    let mut ids = Ids::new();
    let mut budget = MAX_ITEMS;
    let jid = j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let intro = sec(raw.get("intro"));
    let outro = sec(raw.get("outro"));
    let mut br = vec![branch("intro", "", &sv(intro.get("thesis")), intro.get("items"), &mut ids, &jid, &mut budget)];
    let pts: Vec<Value> = raw.get("points").and_then(|v| v.as_array()).map(|a| a.iter().filter(|p| p.is_object()).take(MAX_POINTS).cloned().collect()).unwrap_or_default();
    for p in &pts {
        let name = { let n = sv(p.get("name")); if n.is_empty() { sv(p.get("title")) } else { n } };
        br.push(branch("point", &name, &sv(p.get("thesis")), p.get("items"), &mut ids, &jid, &mut budget));
    }
    br.push(branch("outro", "", &sv(outro.get("thesis")), outro.get("items"), &mut ids, &jid, &mut budget));
    let more = sec(raw.get("more"));
    if more.get("items").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
        let mb = branch("more", "", &sv(more.get("thesis")), more.get("items"), &mut ids, &jid, &mut budget);
        if mb["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false) {
            br.push(mb);
        }
    }
    let n: usize = br.iter().flat_map(|b| b["items"].as_array().cloned().unwrap_or_default()).map(|i| 1 + i["children"].as_array().map(|c| c.len()).unwrap_or(0)).sum();
    if pts.is_empty() || n == 0 {
        return None;
    }
    let jref = j.get("ref").and_then(|v| v.as_str()).unwrap_or("");
    let ref_ = if passage_job(j) { jref.to_string() } else { sv(raw.get("ref")) };
    let purpose = j.get("purpose").and_then(|v| v.as_str()).unwrap_or("");
    Some(json!({
        "id": plan_id, "title": char_head(sv(raw.get("title")).trim(), 120), "ref": char_head(ref_.trim(), 100),
        "info": {"date": "", "place": "", "service": service_of(purpose), "preacher": ""},
        "big": char_head(sv(raw.get("big")).trim(), 300), "branches": br, "updated": now_ms() as u64,
        "study": {"id": jid, "ti": ti, "ref": char_head(jref, 200), "mode": j.get("mode").and_then(|v| v.as_str()).unwrap_or("passage")},
    }))
}

/// 연구 화면에 보일 설계도(링크는 화면이 누를 수 있게 그대로).
pub fn to_md(plan: &Value) -> String {
    static WS: OnceLock<Regex> = OnceLock::new();
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let title = s(plan, "title");
    let mut l = vec![format!("# 설교 설계도: {}", if title.is_empty() { "제목 없음".to_string() } else { title })];
    if !s(plan, "ref").is_empty() {
        l.push(format!("본문: {}", s(plan, "ref")));
    }
    l.push(String::new());
    if !s(plan, "big").is_empty() {
        l.push(format!("> **중심 사상**: {}", s(plan, "big")));
        l.push(String::new());
    }
    let line = |it: &Value, ind: &str, l: &mut Vec<String>| {
        let t = re(&WS, r"\s*\n\s*").replace_all(&s(it, "text"), " ").to_string();
        let link = it.get("link").cloned().unwrap_or(Value::Null);
        let h = if link.is_null() { String::new() } else { href_of(&link) };
        let sr = s(it, "src");
        let is_study = link.get("t").and_then(|v| v.as_str()) == Some("study");
        let src = if !sr.is_empty() && !h.is_empty() && !is_study {
            format!(" — [{sr}]({h})")
        } else if !sr.is_empty() && sr != "AI 설계도" {
            format!(" — {sr}")
        } else {
            String::new()
        };
        l.push(format!("{ind}- {t}{src}"));
    };
    let mut pn = 0;
    for b in plan.get("branches").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let kind = s(&b, "kind");
        let name = s(&b, "name");
        let head = if kind == "point" {
            pn += 1;
            if name.is_empty() { format!("대지 {pn}") } else { format!("대지 {pn}. {name}") }
        } else if !name.is_empty() {
            name
        } else {
            match kind.as_str() {
                "intro" => "서론",
                "outro" => "결론",
                "more" => "더 공부할 것",
                _ => "",
            }
            .to_string()
        };
        l.push(format!("## {head}"));
        if !s(&b, "thesis").is_empty() {
            l.push(format!("*{}*", s(&b, "thesis")));
            l.push(String::new());
        }
        for it in b.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
            line(&it, "", &mut l);
            for c in it.get("children").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                line(&c, "  ", &mut l);
            }
        }
        l.push(String::new());
    }
    format!("{}\n", l.join("\n").trim())
}

/// 설계도 차례의 AI 답 → Ok((화면 글, 설계도)) 또는 Err(오류문).
pub fn finish(j: &Value, ti: usize, md: &str) -> Result<(String, Value), String> {
    let pid = j
        .get("turns")
        .and_then(|t| t.get(ti))
        .and_then(|t| t.get("plan_id"))
        .and_then(|v| v.as_str())
        .filter(|s| valid_id(s))
        .map(|s| s.to_string())
        .unwrap_or_else(|| new_id(&[]));
    match extract(md).and_then(|raw| to_plan(&raw, j, ti, &pid)) {
        Some(p) => Ok((to_md(&p), p)),
        None => Err("AI 가 쓴 설계도 형식을 읽지 못했습니다. '설교 설계도 만들기'를 다시 눌러 주세요.".into()),
    }
}

/// 같은 본문 먼저 보이게: 이 본문과 같은 장이면 2, 같은 책이면 1, 아니면 0.
/// 앱 연구 목록의 near 칸(웹 /api/study/list?ref= 와 같은 뜻). 장 범위는 첫 장만 본다.
pub fn near(a: &str, b: &str) -> i64 {
    let span = |s: &str| -> Option<(i64, Vec<i64>)> {
        let (bk, ch, _) = crate::books::parse_ref(s)?;
        let mut chs = vec![ch];
        // "요 15:1-16:4", "요 15-16" 꼴의 끝 장도 넣는다
        let rest = s.split_once(['-', '~', '–']).map(|x| x.1).unwrap_or("");
        let end: String = rest.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
        let after = rest.trim()[end.len()..].trim_start();
        if !end.is_empty() && (after.starts_with(':') || !s.split_once(['-', '~', '–']).map(|x| x.0.contains(':')).unwrap_or(true)) {
            if let Ok(e) = end.parse::<i64>() {
                for c in ch + 1..=e.min(ch + 30) {
                    chs.push(c);
                }
            }
        }
        Some((bk, chs))
    };
    let (Some(x), Some(y)) = (span(a), span(b)) else { return 0 };
    if x.0 != y.0 {
        return 0;
    }
    if x.1.iter().any(|c| y.1.contains(c)) { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Value {
        json!({"id": "app-20261130-101010-abcd", "ref": "요 15:1-8", "purpose": "주일 설교", "mode": "passage",
               "turns": [{"q": null, "status": "done", "md": "# 보고서\n\n> 한 줄 요약: 붙어 있음\n\n## 본문\n내용 [《주석》 p.3](#/read/abc123/3)\n```choices\n{}\n```"},
                         {"q": PLAN_Q, "kind": "plan", "plan_id": "p176500000000012", "status": "running", "md": ""}]})
    }

    #[test]
    fn prompt_context() {
        let j = job();
        let p = build(&j, 1, false);
        assert!(p.starts_with("[연구] 요 15:1-8 / 주일 설교"));
        assert!(p.contains("[앞에서 쓴 본문 연구]"));
        assert!(p.contains("한 줄 요약"));
        assert!(!p.contains("```choices"));
        assert!(!build(&j, 1, true).contains("[앞에서 쓴"));
    }

    #[test]
    fn parse_and_shape() {
        let md = "앞말\n```plan\n{\"title\": \"참포도나무\", \"ref\": \"요 15:1-8\", \"big\": \"붙어 있으라\",\n \"intro\": {\"thesis\": \"물음\", \"items\": [\"포도밭 장면\nㄴ\"]},\n \"points\": [{\"name\": \"붙어 있음\", \"thesis\": \"t\", \"items\": [{\"text\": \"설명 [《주석》 p.3](#/read/abc123/p.3)\", \"type\": \"comm\"}, {\"text\": \"적용\", \"sub\": [\"은혜: 가지\", \"반응: 믿음\", \"열매: 사랑\"]}]}],\n \"outro\": [\"기도\"], \"more\": [],}\n```";
        let j = job();
        let (out, plan) = finish(&j, 1, md).expect("plan");
        assert_eq!(plan["id"], "p176500000000012");
        assert_eq!(plan["ref"], "요 15:1-8");
        assert_eq!(plan["info"]["service"], "주일");
        assert_eq!(plan["study"]["id"], "app-20261130-101010-abcd");
        let br = plan["branches"].as_array().unwrap();
        assert_eq!(br.len(), 3);
        assert_eq!(br[1]["kind"], "point");
        let it = &br[1]["items"][0];
        assert_eq!(it["text"], "설명 《주석》 p.3");
        assert_eq!(it["link"], json!({"t": "page", "book": "abc123", "page": 3}));
        assert_eq!(br[1]["items"][1]["children"].as_array().unwrap().len(), 3);
        assert_eq!(br[1]["items"][1]["link"]["t"], "study");
        assert!(out.contains("## 대지 1. 붙어 있음"));
        assert!(out.contains("[《주석》 p.3](#/read/abc123/3)"));
        assert!(finish(&j, 1, "형식 없음").is_err());
        assert!(finish(&j, 1, "{\"title\": \"x\", \"points\": []}").is_err());
    }

    #[test]
    fn ids_and_near() {
        let a = new_id(&[]);
        assert!(valid_id(&a), "{a}");
        assert!(!valid_id("p12"));
        assert!(!valid_id("x1234567890"));
        assert_eq!(near("요 15:1-8", "요 15:9-17"), 2);
        assert_eq!(near("요 15:1-8", "요 3:16"), 1);
        assert_eq!(near("요 15:1-8", "롬 8:1"), 0);
        assert_eq!(near("요 14:1-15:8", "요 15:9"), 2);
        assert_eq!(near("요 15:1-8", "성육신"), 0);
    }
}
