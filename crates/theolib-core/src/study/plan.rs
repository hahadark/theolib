//! AI 연구 → 설교 설계도 (웹 서재 scripts/study_plan.py 를 옮김, 2026-11-30. 같은 날 '옮겨 담기'로 고침).
//! 끝난 연구에 '설계도' 차례를 더해 같은 AI 로 JSON 설계도를 쓰게 하고,
//! 그 답을 설교 설계도(ui/plan.js 의 plan 모양)로 바꾼다. 저장은 화면(설계도 host)이 한다.
use crate::study::cite::strip_hidden;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::OnceLock;

pub const PLAN_Q: &str = "[설교 설계도 만들기]";
const MAX_ITEMS: i64 = 400;
const MAX_TEXT: usize = 4000;
const MAX_POINTS: usize = 7;
/// 한 항목 아래 하위 항목
const MAX_SUB: usize = 30;
/// 연구 글이 이보다 길면(글자 수) 자르지 않고 묶음으로 나눠 여러 번 넘긴다.
pub const LONG: usize = 150_000;
/// 설계도 차례의 도구 횟수(클로드 --max-turns): 자료 확인용 read_pages 20번 남짓 + 답.
pub const PLAN_TURNS: u32 = 40;
const KINDS: [&str; 11] = ["verse", "comm", "lex", "article", "page", "illus", "apply", "ai", "memo", "web", "own"];
const TOOL_RULE: &str = "인용 원문·쪽을 확인하거나 연구에 적힌 쪽의 앞뒤 문맥을 볼 때만 read_pages 로 읽는다(20번 이내). 새 자료를 늘리는 일보다 연구에 있는 자료를 옮기는 일이 먼저다.";
const NO_TOOL_RULE: &str = "도구는 쓰지 않는다(파일·명령·브라우저·검색 도구도 쓰지 않는다). 앞에 준 연구 글만으로 쓴다.";

/// 웹 서재 scripts/study_plan.py 의 PROMPT 와 같은 글('요약'이 아니라 '옮겨 담기'). `{tools}` 자리에 도구 규칙을 넣는다.
const PROMPT: &str = r##"[설교 설계도 만들기]
앞에서 쓴 연구를 '설교 설계도'로 옮겨 담는다. 요약하지 않는다. 연구에 있는 자료를 빠짐없이 설계도의 알맞은 칸에 옮기는 일이다.
설계도는 설교 차례(서론 → 대지 2~4개 → 결론)마다 쓸 자료를 놓은 뼈대이고, 설교자는 이 설계도만 보고 원고를 쓴다.

[옮길 자료: 하나도 빠뜨리지 않는다]
- 인용문(주석·책·논문·설교의 직접 인용): 원문 글자 그대로 옮긴다. 줄이거나 다듬지 않는다.
- 원어 풀이(헬라어·히브리어 낱말, 음역, 뜻, 문법), 절별 해설, 주석가마다의 견해, 학자 사이의 같은 점·다른 점·쟁점과 판단.
- 성경 구절(본문과 관련 구절), 신학 주제, 다른 설교자의 개요, 예화, 적용, 제목 후보.
- 출처: 연구에 적힌 링크(#/read/<book_id>/<쪽>)를 link 에 글자 그대로 쓰고, src 에 《책 제목》 쪽(논문은 저자, 「논문 제목」, 학술지 쪽)을 쓴다.
  출처 하나에 항목 하나: 링크가 둘 이상 붙은 내용은 출처마다 항목을 나눈다. 연구에 없는 주소·서지를 지어내지 않는다.
  출처가 없는 내용(연구의 판단·AI 설명)은 link 를 비우고 type 을 "ai" 로 한다.
  연구 본문의 <!--[…](#/read/…)--> 는 화면에 안 보이게 둔 출처 표시다. 그 표시가 붙은 문장·인용·표 줄의 출처이니 그 항목의 src·link 에 옮기고, text 에는 <!-- --> 표시를 쓰지 않는다.

[칸 나누기]
- 대지 수(2~4)는 연구 내용에 맞게 정한다. 사관님이 앞에서 밝힌 뜻(요청, 버튼으로 고른 답, 이어서 묻기의 말: 대지 수·무게, 적용 방향, 제목 등)이 있으면 그대로 따른다.
  연구에 '설교 개요 제안'이 있으면 그 대지 차례와 제목을 따른다.
- 대지마다 항목 8~15개를 쓴다(하위 항목은 따로 센다). 차례: 본문 근거(type "verse", src 는 절 표시) → 원어 풀이 → 주석·견해(출처마다 항목) → 예화 → 적용.
- 적용은 복음 중심·관계 중심으로 쓴다. 대지마다 '적용' 항목(type "apply") 하나를 두고 그 sub 에 세 항목을 이 차례로 쓴다:
  "은혜: 하나님이 (그리스도 안에서) 하신 일" → "반응: 그 은혜에 대한 하나님께의 반응(믿음·회개·신뢰·순종)" → "열매: 그 반응에서 맺히는 삶의 행동".
  행동 지침만 늘어놓는 도덕주의를 피한다.
- 서론은 청중의 삶에서 본문으로 들어가는 길(물음·장면)과 앞 설교와의 연결, 결론은 중심 사상을 다시 묶고 결단·기도로 맺는다.
- 대지·서론·결론에 넣지 못한 자료는 버리지 말고 모두 "more"(더 읽어 볼 자료)에 옮긴다: 남은 주석 견해, 원어, 다른 설교자 개요, 예화, 읽지 못한 자료, 참고한 자료 목록. more 의 개수 제한은 없다.
- 항목 text 길이 제한은 없다. 인용·견해·풀이가 길면 길게 그대로 쓴다. 비슷한 내용을 한 항목으로 뭉쳐 줄이지 않는다.
- {tools}

[답 형식] 다른 말 없이 아래 꼴의 JSON 하나만 ```plan 블록에 쓴다. 버튼 블록(choices)은 쓰지 않는다.
```plan
{"title": "설교 제목", "ref": "설교 본문(예: 요 15:1-8)", "big": "중심 사상 한 문장",
 "intro": {"thesis": "서론이 할 일 한 문장", "items": [항목, ...]},
 "points": [{"name": "대지 제목(짧게)", "thesis": "대지 한 문장", "items": [항목, ...]}],
 "outro": {"thesis": "결론 한 문장", "items": [항목, ...]},
 "more": [더 읽어 볼 자료 항목, ...]}
```
항목 꼴: {"text": "내용", "type": "verse|lex|comm|page|article|illus|apply|ai|own", "src": "출처 표시", "link": "#/read/<book_id>/<쪽> 또는 빈 칸", "sub": [항목, ...]}  (sub 는 한 단계만)
- type: verse 성경 구절, lex 원어 풀이, comm 주석, page 책, article 논문, illus 예화, apply 적용, ai 연구의 판단·설명.
- 블록 안은 올바른 JSON 이어야 한다(문자열 안의 줄바꿈은 \n, 큰따옴표는 \")."##;

/// 설계도 지시문. tools=false 면 도구 없이 앞에 준 글만으로 쓰게 한다(API 키·Gemini).
pub fn prompt_text(tools: bool) -> String {
    PROMPT.replace("{tools}", if tools { TOOL_RULE } else { NO_TOOL_RULE })
}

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

fn chars(s: &str) -> usize {
    s.chars().count()
}

const SEP: &str = "\n\n---\n\n";

/// 앞 차례들의 글(설계도 차례는 빼고), 차례마다 하나.
fn turn_texts(j: &Value, upto: usize) -> Vec<String> {
    let mut out = Vec::new();
    for t in j.get("turns").and_then(|t| t.as_array()).map(|a| &a[..upto.min(a.len())]).unwrap_or(&[]) {
        let md = t.get("md").and_then(|v| v.as_str()).unwrap_or("");
        if t.get("status").and_then(|v| v.as_str()) != Some("done") || md.is_empty() || is_plan(t) {
            continue;
        }
        let md = strip_choices(md);
        match t.get("q").and_then(|v| v.as_str()) {
            Some(q) => out.push(format!("[이어서 묻기] {q}\n\n{md}")),
            None => out.push(md),
        }
    }
    out
}

/// 앞 차례들의 글 전체. 자르지 않는다.
pub fn context(j: &Value, upto: usize) -> String {
    turn_texts(j, upto).join(SEP)
}

/// 줄바꿈 가운데 뒤가 `mark` 로 시작하는 곳에서 나눈다(mark 가 비면 모든 줄바꿈).
fn split_before<'a>(s: &'a str, mark: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, _) in s.match_indices('\n') {
        if s[i + 1..].starts_with(mark) {
            out.push(&s[start..i]);
            start = i + 1;
        }
    }
    out.push(&s[start..]);
    out
}

/// 한 차례가 limit 보다 길면 ## 단락 → ### 단락 → 빈 줄 → 줄 경계에서 나눈다(글자는 버리지 않는다).
fn split_long(s: &str, limit: usize) -> Vec<String> {
    if chars(s) <= limit {
        return vec![s.to_string()];
    }
    let mut pieces = split_before(s, "## ");
    if pieces.len() <= 1 {
        pieces = split_before(s, "### ");
    }
    if pieces.len() <= 1 {
        pieces = s.split("\n\n").collect();
    }
    if pieces.len() <= 1 {
        pieces = split_before(s, "");
    }
    if pieces.len() <= 1 {
        let c: Vec<char> = s.chars().collect();
        return c.chunks(limit).map(|x| x.iter().collect()).collect();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for p in pieces {
        let add = if cur.is_empty() { p.to_string() } else { format!("{cur}\n{p}") };
        if chars(&add) <= limit {
            cur = add;
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if chars(p) > limit {
            let mut sub = split_long(p, limit);
            cur = sub.pop().unwrap_or_default();
            out.append(&mut sub);
        } else {
            cur = p.to_string();
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 연구 글을 limit 안쪽 묶음으로: 차례 경계에서 먼저 나누고, 한 차례가 너무 길면 단락에서 나눈다.
pub fn context_parts(j: &Value, upto: usize, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for t in turn_texts(j, upto) {
        for piece in split_long(&t, limit) {
            let add = if cur.is_empty() { piece.clone() } else { format!("{cur}{SEP}{piece}") };
            if chars(&add) <= limit {
                cur = add;
            } else {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
                cur = piece;
            }
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    if parts.is_empty() {
        parts.push(String::new());
    }
    parts
}

fn kind_label(j: &Value) -> &'static str {
    match j.get("mode").and_then(|v| v.as_str()) {
        Some("papers") => "논문 연구",
        Some("topic") => "주제 연구",
        _ => "본문 연구",
    }
}

fn head(j: &Value) -> String {
    let g = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut h = format!("[연구] {} / {}", g("ref"), g("purpose"));
    if !g("notes").is_empty() {
        h.push_str(&format!("\n[사관님 요청·청중 정보]\n{}", g("notes")));
    }
    h
}

/// 설계도 차례의 지시문. resumed(클로드 대화 이어 가기)면 앞 연구가 대화에 있으니 다시 넣지 않는다.
pub fn build(j: &Value, ti: usize, resumed: bool, tools: bool) -> String {
    if resumed {
        return format!("{}\n\n{}", head(j), prompt_text(tools));
    }
    format!("{}\n\n[앞에서 쓴 {}]\n{}\n\n{}", head(j), kind_label(j), context(j, ti), prompt_text(tools))
}

/// 연구가 LONG 보다 길 때 k(0부터)/n 번째 묶음의 지시문. prev: 앞 묶음까지 만든 설계도(JSON).
pub fn build_part(j: &Value, k: usize, n: usize, part: &str, prev: Option<&serde_json::Map<String, Value>>, tools: bool) -> String {
    let note = format!(
        "[나눠 보냄] 연구 글이 길어 {n}묶음으로 나눠 보낸다. 지금은 {}/{n}묶음이다. {}",
        k + 1,
        if k == 0 {
            "이 묶음의 자료로 설계도를 쓴다. 다음 묶음의 자료는 다음에 더한다."
        } else {
            "아래 [지금까지 만든 설계도]를 지우거나 줄이지 말고, 이 묶음의 자료를 알맞은 칸에 더해 설계도 전체를 다시 쓴다."
        }
    );
    let mut s = vec![head(j), note];
    if let Some(p) = prev {
        s.push(format!("[지금까지 만든 설계도]\n```plan\n{}\n```", Value::Object(p.clone())));
    }
    s.push(format!("[앞에서 쓴 {}: {}/{n}묶음]\n{part}", kind_label(j), k + 1));
    s.push(prompt_text(tools));
    s.join("\n\n")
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

/// 남은 항목 수와 한도로 뺀 항목 수.
struct Budget {
    left: i64,
    dropped: i64,
}

fn mdlink() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\[([^\]]+)\]\((#/[^)\s]+|https?://[^)\s]+)\)")
}

fn bold() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\*\*([^*]+)\*\*")
}

fn subs_of(x: &Value) -> Vec<Value> {
    ["sub", "children"].iter().find_map(|k| x.get(*k).and_then(|v| v.as_array()).filter(|a| !a.is_empty())).cloned().unwrap_or_default()
}

fn link_type(link: &Value) -> &str {
    link.get("t").and_then(|v| v.as_str()).unwrap_or("")
}

fn item(x: &Value, ids: &mut Ids, jid: &str, budget: &mut Budget, top: bool) -> Option<Value> {
    let owned;
    let x = match x {
        Value::String(s) => {
            owned = json!({"text": s});
            &owned
        }
        Value::Object(_) => x,
        _ => return None,
    };
    if budget.left <= 0 {
        budget.dropped += 1 + if top { subs_of(x).len() as i64 } else { 0 };
        return None;
    }
    let mut text = sv(x.get("text")).trim().to_string();
    let mut src = strip_hidden(&sv(x.get("src"))).trim().to_string();
    let mut link = link_of(&sv(x.get("link")));
    // 글 안에 [이름](#/read/…) 꼴 링크가 있으면 첫 것을 출처로(나머지는 하위 항목으로), 글은 이름만 남긴다
    let mut found: Vec<(String, String)> = mdlink().captures_iter(&text).map(|m| (m[1].to_string(), m[2].to_string())).collect();
    if !found.is_empty() && link.is_null() {
        let (name, href) = found.remove(0);
        link = link_of(&href);
        if src.is_empty() {
            src = name;
        }
    }
    let mut extra: Vec<(String, Value)> = Vec::new();
    for (name, href) in found {
        let lk = link_of(&href);
        if !lk.is_null() && lk != link && extra.iter().all(|e| e.1 != lk) {
            extra.push((name, lk));
        }
    }
    // 숨은 출처 표시는 링크만 위에서 거두고 글에서는 뺀다
    text = mdlink().replace_all(&strip_hidden(&text), "$1").to_string();
    text = bold().replace_all(&text, "$1").trim().to_string();
    if text.is_empty() {
        return None;
    }
    let lt = link_type(&link).to_string();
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
    let own = ["ai", "own", "illus", "apply"].contains(&kind.as_str());
    if link.is_null() && own && !jid.is_empty() {
        link = json!({"t": "study", "id": jid});
    }
    if src.is_empty() && own {
        src = "AI 설계도".into();
    }
    budget.left -= 1;
    let mut children = Vec::new();
    if top {
        // 4000자가 넘는 글은 자르지 않고 '(이어서)' 하위 항목으로(웹판은 토막을 앞에 끼워 거꾸로 놓이는데 여기서는 글 차례대로 둔다)
        let all: Vec<char> = text.chars().collect();
        let mut subs: Vec<Value> = all
            .chunks(MAX_TEXT)
            .skip(1)
            .map(|c| json!({"text": c.iter().collect::<String>(), "type": kind, "src": char_head(&format!("{src} (이어서)"), 200), "link": href_of(&link)}))
            .collect();
        subs.extend(subs_of(x));
        for (name, lk) in &extra {
            subs.push(json!({"text": name, "type": "page", "src": name, "link": href_of(lk)}));
        }
        for c in subs.iter().take(MAX_SUB) {
            if let Some(cc) = item(c, ids, jid, budget, false) {
                children.push(cc);
            }
        }
        budget.dropped += subs.len().saturating_sub(MAX_SUB) as i64;
    }
    Some(json!({"id": ids.next("i"), "text": char_head(&text, MAX_TEXT), "src": char_head(&src, 200), "kind": kind, "link": link, "note": "", "children": children}))
}

fn branch(kind: &str, name: &str, thesis: &str, items: Option<&Value>, ids: &mut Ids, jid: &str, budget: &mut Budget) -> Value {
    let mut out = Vec::new();
    for x in items.and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        if let Some(it) = item(x, ids, jid, budget, true) {
            out.push(it);
        }
    }
    json!({"id": ids.next("b"), "kind": kind, "name": char_head(strip_hidden(name).trim(), 80), "thesis": char_head(strip_hidden(thesis).trim(), 300), "items": out})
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

/// 설계도의 모든 항목(하위 항목 포함).
fn all_items(br: &[Value]) -> impl Iterator<Item = &Value> {
    br.iter()
        .flat_map(|b| b["items"].as_array().into_iter().flatten())
        .flat_map(|it| std::iter::once(it).chain(it["children"].as_array().into_iter().flatten()))
}

/// AI 의 JSON → 설계도. 모양이 너무 어긋나면 None.
pub fn to_plan(raw: &serde_json::Map<String, Value>, j: &Value, ti: usize, plan_id: &str) -> Option<Value> {
    let mut ids = Ids::new();
    let mut budget = Budget { left: MAX_ITEMS, dropped: 0 };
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
    if pts.is_empty() || all_items(&br).next().is_none() {
        return None;
    }
    add_missing(&mut br, j, ti, &mut ids, &jid, &mut budget);
    let jref = j.get("ref").and_then(|v| v.as_str()).unwrap_or("");
    let ref_ = if passage_job(j) { jref.to_string() } else { sv(raw.get("ref")) };
    let purpose = j.get("purpose").and_then(|v| v.as_str()).unwrap_or("");
    Some(json!({
        "id": plan_id, "title": char_head(strip_hidden(&sv(raw.get("title"))).trim(), 120), "ref": char_head(ref_.trim(), 100),
        "info": {"date": "", "place": "", "service": service_of(purpose), "preacher": ""},
        "big": char_head(strip_hidden(&sv(raw.get("big"))).trim(), 300), "branches": br, "updated": now_ms() as u64,
        "study": {"id": jid, "ti": ti, "ref": char_head(jref, 200), "mode": j.get("mode").and_then(|v| v.as_str()).unwrap_or("passage")},
        "dropped": budget.dropped,
    }))
}

// ---------------------------------------------------------------- 빠진 인용·출처 채우기

const MISSING_TITLE: &str = "연구에 있으나 AI 설계도에 빠진 인용·출처 (자동으로 더함)";

/// 한 줄의 마크다운 → 맨글(앞의 목록·인용 표시도 뺀다).
fn plain(s: &str) -> String {
    static ITALIC: OnceLock<Regex> = OnceLock::new();
    static CODE: OnceLock<Regex> = OnceLock::new();
    static MARK: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    let s = strip_hidden(s);
    let s = mdlink().replace_all(&s, "$1");
    let s = bold().replace_all(&s, "$1");
    let s = re(&ITALIC, r"(^|[^*])\*([^*\n]+)\*").replace_all(&s, "$1$2");
    let s = re(&CODE, r"`([^`]+)`").replace_all(&s, "$1");
    let s = re(&MARK, r"^\s*(?:[-*+]|\d+[.)]|>)\s*").replace_all(&s, "");
    re(&WS, r"\s+").replace_all(&s, " ").trim().to_string()
}

/// 견주기용: 빈칸·따옴표·구두점을 없앤 글.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !"\"'“”‘’.,·…".contains(*c)).collect()
}

struct Missing {
    item: Value,
    subs: Vec<Value>,
}

/// AI 가 옮기지 못한 연구의 인용(따옴표 12자 이상)과 서재 출처 링크를 규칙으로 찾아 'more' 칸에 그대로 더한다.
/// '빠짐없이 옮겨 담기'를 지시문에만 맡기지 않는다. 인용은 그 줄 전체(출처 링크 포함)를 한 항목으로.
fn add_missing(br: &mut Vec<Value>, j: &Value, ti: usize, ids: &mut Ids, jid: &str, budget: &mut Budget) {
    static QUOTE: OnceLock<Regex> = OnceLock::new();
    let quote = re(&QUOTE, r#""([^"\n]{12,400})"|“([^”\n]{12,400})”"#);
    let page_key = |lk: &Value| (lk["book"].as_str().unwrap_or("").to_string(), lk["page"].as_i64().unwrap_or(0));
    let mut have = squash(&all_items(br).map(|i| i["text"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n"));
    let mut links: HashSet<(String, i64)> = all_items(br).filter(|i| link_type(&i["link"]) == "page").map(|i| page_key(&i["link"])).collect();
    let mut adds: Vec<Missing> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for t in turn_texts(j, ti) {
        for line in t.lines() {
            let start = line.trim_start();
            if start.is_empty() || start.starts_with('|') || start.starts_with('#') {
                continue;
            }
            let lks: Vec<(String, Value)> = mdlink()
                .captures_iter(line)
                .map(|m| (m[1].to_string(), link_of(&m[2])))
                .filter(|(_, lk)| link_type(lk) == "page")
                .collect();
            let text = plain(line);
            let missing_quote = quote.captures_iter(&text).any(|m| {
                let q = squash(m.get(1).or_else(|| m.get(2)).map(|x| x.as_str()).unwrap_or(""));
                !q.is_empty() && !have.contains(&q)
            });
            let missing: Vec<(String, Value)> = lks.iter().filter(|(_, lk)| !links.contains(&page_key(lk))).cloned().collect();
            if !(missing_quote || !missing.is_empty()) || seen.contains(&text) {
                continue;
            }
            seen.insert(text.clone());
            let first = missing.first().or_else(|| lks.first());
            let item = json!({
                "text": text, "type": if first.is_some() { "page" } else { "ai" },
                "src": first.map(|(n, _)| plain(n)).unwrap_or_default(),
                "link": first.map(|(_, lk)| href_of(lk)).unwrap_or_default(),
            });
            let subs = missing.iter().skip(1).map(|(n, lk)| json!({"text": plain(n), "type": "page", "src": plain(n), "link": href_of(lk)})).collect();
            links.extend(missing.iter().map(|(_, lk)| page_key(lk)));
            have.push_str(&squash(&text));
            adds.push(Missing { item, subs });
        }
    }
    if adds.is_empty() {
        return;
    }
    if !br.iter().any(|b| b["kind"] == "more") {
        br.push(json!({"id": ids.next("b"), "kind": "more", "name": "", "thesis": "", "items": []}));
    }
    if budget.left <= 0 {
        budget.dropped += 1 + adds.len() as i64;
        return;
    }
    budget.left -= 1;
    let head_id = ids.next("i");
    let mut children = Vec::new();
    for a in &adds {
        if let Some(c) = item(&a.item, ids, jid, budget, false) {
            children.push(c);
            // 같은 줄의 둘째 출처부터는 형제 항목으로(두 단계까지만)
            for s in &a.subs {
                if let Some(c2) = item(s, ids, jid, budget, false) {
                    children.push(c2);
                }
            }
        }
    }
    let link = if jid.is_empty() { Value::Null } else { json!({"t": "study", "id": jid}) };
    let head = json!({"id": head_id, "text": MISSING_TITLE, "src": "AI 설계도", "kind": "ai", "link": link, "note": "", "children": children});
    if let Some(items) = br.iter_mut().find(|b| b["kind"] == "more").and_then(|b| b["items"].as_array_mut()) {
        items.push(head);
    }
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
    let n = plan.get("branches").and_then(|v| v.as_array()).map(|a| all_items(a).count()).unwrap_or(0);
    let dropped = plan.get("dropped").and_then(|v| v.as_i64()).unwrap_or(0);
    let lost = if dropped > 0 { format!(" · 한도({MAX_ITEMS}개)로 {dropped}개를 넣지 못했습니다(연구 화면에서 원문을 보세요)") } else { String::new() };
    l.push(format!("*항목 {n}개{lost}*"));
    l.push(String::new());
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
        let p = build(&j, 1, false, true);
        assert!(p.starts_with("[연구] 요 15:1-8 / 주일 설교"));
        assert!(p.contains("[앞에서 쓴 본문 연구]"));
        assert!(p.contains("한 줄 요약"));
        assert!(!p.contains("```choices"));
        assert!(!build(&j, 1, true, true).contains("[앞에서 쓴"));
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
    fn copy_not_summary_and_whole_research() {
        let long = format!("머리\n\n## 긴 단락\n{}\n끝말 표시", "가나다라 ".repeat(20000));
        let j = json!({"id": "x", "ref": "요 15:1-8", "purpose": "주일 설교", "mode": "passage", "notes": "청년부",
                       "turns": [{"q": null, "status": "done", "md": long}]});
        let p = build(&j, 1, false, true);
        assert!(p.contains("요약하지 않는다") && p.contains("20번 이내"));
        assert!(p.contains("[사관님 요청·청중 정보]\n청년부"));
        assert!(p.contains("끝말 표시") && !p.contains("가운데 줄임") && !p.contains("{tools}"));
        assert!(build(&j, 1, false, false).contains("도구는 쓰지 않는다"));
        // 나눠 보내도 글자를 버리지 않는다
        let parts = context_parts(&j, 1, 30000);
        assert!(parts.len() > 3);
        assert!(parts.iter().all(|x| x.chars().count() <= 30000));
        let kept: usize = parts.iter().map(|x| x.matches("가나다라").count()).sum();
        assert_eq!(kept, 20000);
        let part = build_part(&j, 1, 3, "묶음글", extract("{\"title\": \"앞\", \"points\": [1]}").as_ref(), true);
        assert!(part.contains("2/3묶음") && part.contains("[지금까지 만든 설계도]") && part.contains("묶음글"));
    }

    fn items_of(plan: &Value) -> Vec<Value> {
        all_items(plan["branches"].as_array().unwrap()).cloned().collect()
    }

    #[test]
    fn new_kinds_long_text_many_links() {
        let j = job();
        let long = "긴".repeat(9000);
        let raw = json!({"points": [{"name": "대지", "items": [
            {"text": "예화 하나", "type": "illus"},
            {"text": "적용", "type": "apply"},
            {"text": long, "type": "comm", "src": "《주석》", "link": "#/read/abc123/3"},
            {"text": "[《가》 1](#/read/aaa/1) 그리고 [《나》 2](#/read/bbb/2)"}
        ]}]});
        let plan = to_plan(raw.as_object().unwrap(), &j, 1, "p176500000000012").unwrap();
        let it = plan["branches"][1]["items"].as_array().unwrap().clone();
        assert_eq!(it[0]["kind"], "illus");
        assert_eq!(it[0]["link"]["t"], "study");
        assert_eq!(it[1]["kind"], "apply");
        assert_eq!(it[2]["text"].as_str().unwrap().chars().count(), 4000);
        let rest = it[2]["children"].as_array().unwrap();
        assert_eq!(rest.len(), 2);
        assert_eq!(rest[0]["src"], "《주석》 (이어서)");
        assert_eq!(rest[1]["text"].as_str().unwrap().chars().count(), 1000);
        assert_eq!(it[3]["link"]["book"], "aaa");
        assert_eq!(it[3]["children"][0]["link"]["book"], "bbb");
        assert_eq!(plan["dropped"], 0);
    }

    #[test]
    fn missing_quotes_and_links_added() {
        let md = "# 보고서\n### 제목 속 \"성경 구절은 건너뜁니다 열두 자\"\n- 칼빈: \"하나님께서는 맹수를 순간적으로 길들이셨다\" ([《칼빈》 288쪽](#/read/e38/288))\n- 이미 옮긴 말 ([《주석》 p.3](#/read/abc123/3))\n- 두 출처 ([《다》 5](#/read/ccc/5)) 와 ([《라》 6](#/read/ddd/6))\n| 표 | \"표 안의 인용은 건너뜁니다 열두\" |";
        let j = json!({"id": "x", "ref": "행 7:54", "purpose": "주일 설교", "turns": [{"q": null, "status": "done", "md": md}]});
        let raw = json!({"points": [{"name": "대지", "items": [{"text": "이미 옮긴 말", "link": "#/read/abc123/3"}]}]});
        let plan = to_plan(raw.as_object().unwrap(), &j, 1, "p176500000000012").unwrap();
        let more = plan["branches"].as_array().unwrap().iter().find(|b| b["kind"] == "more").unwrap();
        let head = &more["items"][0];
        assert_eq!(head["text"], MISSING_TITLE);
        let kids = head["children"].as_array().unwrap();
        assert_eq!(kids.len(), 3, "{kids:?}");
        assert!(kids[0]["text"].as_str().unwrap().contains("길들이셨다"));
        assert_eq!(kids[0]["link"], json!({"t": "page", "book": "e38", "page": 288}));
        assert_eq!(kids[1]["link"]["book"], "ccc");
        assert_eq!(kids[2]["link"]["book"], "ddd");
        // 빠진 것이 없으면 아무것도 더하지 않는다
        let all: Vec<Value> = items_of(&plan).iter().filter(|i| i["text"] != MISSING_TITLE).map(|i| json!({"text": i["text"], "link": href_of(&i["link"])})).collect();
        let again = to_plan(json!({"points": [{"items": all}]}).as_object().unwrap(), &j, 1, "p176500000000012").unwrap();
        assert!(!items_of(&again).iter().any(|i| i["text"] == MISSING_TITLE));
    }

    #[test]
    fn limit_reports_dropped() {
        let j = job();
        let many: Vec<Value> = (0..450).map(|i| json!(format!("항목 {i}"))).collect();
        let raw = json!({"points": [{"name": "대지", "items": many}]});
        let plan = to_plan(raw.as_object().unwrap(), &j, 1, "p176500000000012").unwrap();
        assert_eq!(items_of(&plan).len(), 400);
        assert!(plan["dropped"].as_i64().unwrap() >= 50);
        assert!(to_md(&plan).contains("넣지 못했습니다"));
    }

    /// 웹 test_study_plan_import.py 의 LONG_REPORT 그대로.
    const LONG_REPORT: &str = r##"# 행 7:54-60 본문 연구
> **한 줄 요약:** 일어서 계신 예수님을 본 스데반.

## 1. 본문의 자리와 배경
- **전환점.** 스데반의 순교는 분기점이다 ([《옥스퍼드 원어성경대전》 537쪽](#/read/177d54057535/537)). 《NIV 적용주석》은 문을 상황적으로 열었다고 정리한다 ([《NIV 적용주석 사도행전》 312쪽](#/read/24301995a31e/312)).
- 논문: Loba-Mkole은 문학적 경첩이라 분석한다 ([Loba-Mkole, 《HTS》 61, 학술지 306쪽](#/read/pad613dae2a4/16)).

## 4. 핵심 낱말
- **διεπρίοντο (디에프리온토):** 톱으로 켜다 ([《그랜드종합주석 · 사도행전》 128쪽](#/read/291c300bc7af/128)).

> 칼빈: "하나님께서는 가장 맹렬하게 날뛰는 맹수를 순간적으로 길들이셨다" ([《칼빈주석5》 288쪽](#/read/e38aca63bb80/288))

## 7. 설교 개요 제안
**제목 후보**
1. 「나를 향해 일어서 계신 예수님」

**서론 (지난주와 연결)**
- 지난 두 주를 짧게 되짚는다.

**대지 1. 같은 말씀, 정반대의 두 얼굴 (54절)**
- **본문 근거:** 54절 "마음에 찔려"
- **적용 (은혜 → 응답 → 열매):**
  - *은혜:* 하나님이 찌르실 때는 살리시려는 사랑이다([《옥스퍼드 원어성경대전》 641쪽](#/read/177d54057535/641)).
  - *응답:* 귀를 막지 않는다.
  - *열매:* 멈추어 기도한다.

**대지 2. 하늘에서는 주님이 일어서셨습니다 (55-56절)**
- 서 계신 예수님.

**결론 및 통성기도**
- 성령 충만은 예수님 충만이다.

## 8. 예화와 적용 거리
- **존 웨슬리의 말:** "우리 교인들은 잘 죽는다" ([《사도행전 5》 514쪽](#/read/1d56fb99ab0a/514)).

| 설교자 | 제목 |
|---|---|
| 곽선희 | 「성령 충만한 자의 고백」 |

```choices
{"questions": []}
```
"##;

    fn hidden_job() -> Value {
        json!({"id": "20261201-000000-abcd", "ref": "행 7:54-60", "mode": "passage", "purpose": "금요기도회 설교",
               "turns": [{"q": null, "status": "done", "md": crate::study::cite::hide(LONG_REPORT)}, {"kind": "plan", "plan_id": "p1764460800000"}]})
    }

    #[test]
    fn ai_item_with_marker() {
        let raw = json!({"title": "t", "points": [{"name": "a <!--[《x》 1쪽](#/read/x/1)-->", "items": [
            {"text": "분기점이다 <!--[《옥스퍼드》 537쪽](#/read/177d54057535/537)-->.", "type": "comm"}]}]});
        let plan = to_plan(raw.as_object().unwrap(), &hidden_job(), 1, "p1764460800000").unwrap();
        let it = &plan["branches"][1]["items"][0];
        assert_eq!(it["text"], "분기점이다.");
        assert_eq!(it["src"], "《옥스퍼드》 537쪽");
        assert_eq!(it["link"], json!({"t": "page", "book": "177d54057535", "page": 537}));
        assert_eq!(plan["branches"][1]["name"], "a");
        assert!(prompt_text(true).contains("<!--[…](#/read/…)-->"));
    }

    #[test]
    fn missing_links_added_from_hidden_report() {
        let raw = json!({"title": "t", "points": [{"name": "a", "items": [{"text": "하나"}]}]});
        let plan = to_plan(raw.as_object().unwrap(), &hidden_job(), 1, "p1764460800000").unwrap();
        let items = items_of(&plan);
        let got: HashSet<(String, i64)> = items.iter().filter(|c| c["link"]["t"] == "page")
            .map(|c| (c["link"]["book"].as_str().unwrap().to_string(), c["link"]["page"].as_i64().unwrap())).collect();
        let want = regex::Regex::new(r"#/read/([\w-]+)/(\d+)").unwrap();
        for m in want.captures_iter(LONG_REPORT) {
            assert!(got.contains(&(m[1].to_string(), m[2].parse().unwrap())), "{} {}", &m[1], &m[2]);
        }
        for c in &items {
            let (t, s) = (c["text"].as_str().unwrap(), c["src"].as_str().unwrap());
            assert!(!t.contains("<!--") && !t.contains("-->") && !s.contains("<!--"), "{t} / {s}");
        }
        assert!(items.iter().any(|c| c["text"].as_str().unwrap().contains("맹수를 순간적으로") && c["link"]["book"] == "e38aca63bb80"));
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
