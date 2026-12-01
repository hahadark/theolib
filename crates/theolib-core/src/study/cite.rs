//! AI 연구 보고서의 출처 정리 (웹 서재 scripts/study_cite.py 를 옮김, 2026-12-01).
//! 본문의 출처는 화면에 보이지 않는 표시 `<!--[《책》 23쪽](#/read/<id>/23)-->` 로만 남긴다. 설교 설계도(ui/plan.js·study::plan)는
//! 이 표시 속 링크로 문장과 출처를 짝짓는다. 아래쪽 목록 절(더 읽어 볼 자료·참고한 자료·읽은 논문)의 링크는 보이게 둔다.
//! AI 가 지시를 어기고 보이는 인라인 출처를 써도 여기서 숨은 표시로 바꾸고, 본문에서 쓴 자료가 목록에 없으면 '참고한 자료'에 더한다.
use regex::{Captures, Regex};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

/// 숨은 표시(안에 `-->` 가 없는 HTML 주석). 파이썬의 `<!--(?:(?!-->)[\s\S])*-->` 와 같다.
const COMMENT: &str = r"<!--(?:[^-]|-[^-]|--+[^->])*-*-->";
/// 한 줄 안의 숨은 표시.
const COMMENT_LINE: &str = r"<!--(?:[^-\n]|-[^-\n]|--+[^->\n])*-*-->";
const PAGE: &str = r"(?:(?:학술지|PDF)\s*)?(?:pp?\.\s*\d+(?:\s*[-–~]\s*\d+)?(?:\s*(?:쪽|면))?|\d+(?:\s*[-–~]\s*\d+)?\s*(?:쪽|면|페이지))";
const REFS_TITLE: &str = "## 참고한 자료";

macro_rules! re {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new(&$pat).expect("cite regex"))
        }
    };
}

re!(comment, COMMENT);
re!(hidden, format!(r"[ \t]*{COMMENT}"));
re!(link, r"\[((?:[^\[\]\n]|\[[^\[\]\n]*\])+)\]\((?:https://theology\.hahadark-media\.workers\.dev/)?#/(read|view)/([\w-]+)/(?:p\.?\s*)?(\d+)\)");
re!(page_tail, format!(r"[\s,]*{PAGE}(?:\s*부근)?\s*$"));
re!(page_any, PAGE);
re!(list_title, r"^(?:\d+[.)]\s*)?(?:\*\*)?\s*(더 읽어\s?볼|참고한 자료|참고 자료|참고한 논문|참고 논문|읽은 논문|찾았지만 읽지 못한|인용한 자료)");
re!(head, r"^\s*(#{1,6})\s+(.*)$");
re!(bold_title, r"^\s*\*\*([^*]+)\*\*\s*[:：]?\s*$");
re!(titles_in, r"《[^》]*》|「[^」]*」|『[^』]*』");
re!(book_mark, r"《[^》]+》");
re!(joiners, r"참고|참조|출처|같은 책|위의 책|그리고|및|cf\.|see|[\s;,·/:–—\-.\d]+");
re!(holder, "\u{1}(\\d+)\u{1}");
re!(next_holder, "^\\s*(?:[,;·/]\\s*)?\u{1}(\\d+)\u{1}");
re!(only_marks, r"^\s*(?:(?:[-*+>#]|\d+[.)])\s*)*$");
re!(label_end, r"[|:：—–\-]\s*(?:\*\*)?$");
re!(front, format!(r"([^\d\s*#>|.\-])([.!?。])[ \t]*((?:{COMMENT_LINE}[ \t]*)+)"));
re!(after_table, format!(r"\|[ \t]*((?:{COMMENT_LINE}[ \t]*)+)$"));
re!(list_only, r"^(?:(?:[-*+>]|\d+[.)])\s*)*$");
re!(rule_line, r"^[-*_|:\s]+$");
re!(p_link, r"\(#/(read|view)/([\w-]+)/p\.?\s*(\d+)\)");

/// 숨은 표시를 뺀 글.
pub fn strip_hidden(s: &str) -> Cow<'_, str> {
    hidden().replace_all(s, "")
}

fn marker(parts: &[String]) -> String {
    let parts: Vec<String> = parts.iter().map(|p| if link().is_match(p) { p.clone() } else { p.replace("--", "–") }).collect();
    format!("<!--{}-->", parts.join("; "))
}

/// '《칼빈주석5》 288쪽' → '《칼빈주석5》'
fn name_of(label: &str) -> String {
    page_tail().replace_all(label, "").trim_matches([' ', ',']).to_string()
}

/// 괄호 안에서 책·논문 제목, 쪽수, 이음말을 뺀 나머지(길면 출처 괄호가 아니라 설명 괄호)
fn residue(inner: &str) -> String {
    let s = holder().replace_all(inner, "");
    let s = titles_in().replace_all(&s, "");
    let s = page_any().replace_all(&s, "");
    joiners().replace_all(&s, "").into_owned()
}

/// 자리표시자에 담아 둔 것.
enum Kept {
    Comment(String),
    /// 보이는 서재 링크: (이름, [이름](#/read/…) 꼴)
    Link { label: String, raw: String },
}

struct Store(Vec<Kept>);

impl Store {
    fn keep(&mut self, v: Kept) -> String {
        self.0.push(v);
        format!("\u{1}{}\u{1}", self.0.len() - 1)
    }
    fn get(&self, n: &str) -> Option<&Kept> {
        n.parse::<usize>().ok().and_then(|i| self.0.get(i))
    }
    fn is_link(&self, n: &str) -> bool {
        matches!(self.get(n), Some(Kept::Link { .. }))
    }
    fn raw_links(&self, t: &str) -> Vec<String> {
        holder()
            .captures_iter(t)
            .filter_map(|c| match self.get(&c[1]) {
                Some(Kept::Link { raw, .. }) => Some(raw.clone()),
                _ => None,
            })
            .collect()
    }

    /// 괄호 출처를 숨은 표시로(설명 괄호는 그 안만 다시 살핀다).
    fn parens(&mut self, t: &str) -> String {
        let c: Vec<char> = t.chars().collect();
        let n = c.len();
        let mut out = String::new();
        let mut i = 0;
        while i < n {
            if c[i] != '(' && c[i] != '（' {
                out.push(c[i]);
                i += 1;
                continue;
            }
            let (mut d, mut j) = (0i32, i);
            while j < n {
                if c[j] == '(' || c[j] == '（' {
                    d += 1;
                } else if c[j] == ')' || c[j] == '）' {
                    d -= 1;
                    if d == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if j >= n {
                out.extend(&c[i..]);
                break;
            }
            let inner: String = c[i + 1..j].iter().collect();
            let links = self.raw_links(&inner);
            let cite = !links.is_empty() || (book_mark().is_match(&inner) && page_any().is_match(&inner));
            if cite && residue(&inner).chars().count() <= 20 {
                let mk = if links.is_empty() { marker(&[inner.trim().to_string()]) } else { marker(&links) };
                out.truncate(out.trim_end_matches([' ', '\t']).len());
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&self.keep(Kept::Comment(mk)));
            } else {
                let within = self.parens(&inner);
                out.push(c[i]);
                out.push_str(&within);
                out.push(c[j]);
            }
            i = j + 1;
        }
        out
    }
}

/// 본문 한 줄: 보이는 서재 링크·괄호 출처를 숨은 표시로
fn body_line(line: &str) -> String {
    let mut store = Store(Vec::new());
    let s = comment().replace_all(line, |m: &Captures| store.keep(Kept::Comment(m[0].to_string()))).into_owned();
    let s = link()
        .replace_all(&s, |m: &Captures| store.keep(Kept::Link { label: m[1].to_string(), raw: format!("[{}](#/{}/{}/{})", &m[1], &m[2], &m[3], &m[4]) }))
        .into_owned();
    let mut s = store.parens(&s);

    // 괄호 밖에 남은 링크(이어진 것은 한 묶음)
    let mut pos = 0;
    loop {
        let found = holder().captures_iter(&s[pos..]).find(|c| store.is_link(&c[1])).and_then(|c| {
            let m = c.get(0)?;
            Some((pos + m.start(), pos + m.end(), c[1].to_string()))
        });
        let Some((a, mut b, first)) = found else { break };
        let mut group = vec![first];
        while let Some(nx) = next_holder().captures(&s[b..]) {
            if !store.is_link(&nx[1]) {
                break;
            }
            group.push(nx[1].to_string());
            b += nx[0].len();
        }
        let before = holder().replace_all(&s[..a], "").trim_end().to_string();
        let after = holder().replace_all(&s[b..], "").trim_start().to_string();
        let trailing = after.chars().next().is_none_or(|c| ".。!?;|".contains(c));
        let prose = !before.is_empty() && !only_marks().is_match(&before) && !label_end().is_match(&before);
        let (raws, labels): (Vec<String>, Vec<String>) = group
            .iter()
            .filter_map(|n| match store.get(n) {
                Some(Kept::Link { label, raw }) => Some((raw.clone(), label.clone())),
                _ => None,
            })
            .unzip();
        let mk = store.keep(Kept::Comment(marker(&raws)));
        if trailing && prose && labels.iter().all(|l| page_tail().is_match(l)) {
            let head = s[..a].trim_end_matches([' ', '\t']);
            pos = head.len() + 1 + mk.len();
            s = format!("{head} {mk}{}", &s[b..]);
        } else {
            let vis = labels.iter().map(|l| name_of(l)).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ");
            let rep = if vis.is_empty() { mk } else { format!("{vis} {mk}") };
            pos = a + rep.len();
            s = format!("{}{rep}{}", &s[..a], &s[b..]);
        }
    }
    for _ in 0..3 {
        s = holder()
            .replace_all(&s, |m: &Captures| match store.get(&m[1]) {
                Some(Kept::Comment(c)) => c.clone(),
                Some(Kept::Link { raw, .. }) => raw.clone(),
                None => m[0].to_string(),
            })
            .into_owned();
        if !s.contains('\u{1}') {
            break;
        }
    }
    // '문장. <!--…-->' → '문장 <!--…-->.' (설계도의 문장 나누기에서 출처가 다음 문장에 붙지 않게)
    s = front()
        .replace_all(&s, |m: &Captures| {
            let marks = &m[3];
            let tail = if marks.ends_with([' ', '\t']) { " " } else { "" };
            format!("{} {}{}{tail}", &m[1], marks.trim(), &m[2])
        })
        .into_owned();
    if s.trim_end().starts_with('|') {
        // 표 줄 끝 바깥의 표시는 마지막 칸 안으로
        s = after_table().replace_all(s.trim_end(), |m: &Captures| format!("{} |", m[1].trim())).into_owned();
    }
    s
}

/// 줄 끝에 표시를 붙인다(표 줄이면 마지막 칸 안, 마침표로 끝나면 그 앞)
fn add_to(line: &str, marks: &[String]) -> String {
    let mk = marks.concat();
    let t = line.trim_end();
    if t.trim_start().starts_with('|') {
        if let Some(x) = t.strip_suffix('|') {
            return format!("{} {mk} |", x.trim_end());
        }
    }
    match t.chars().last() {
        Some(c) if ".!?。".contains(c) => format!("{} {mk}{c}", &t[..t.len() - c.len_utf8()]),
        _ => format!("{t} {mk}"),
    }
}

/// 제목 줄·표시만 있는 줄의 표시를 가까운 본문 줄로 옮긴다(설계도가 제목 줄의 링크를 읽지 않고, 빈 줄의 링크는 잃으므로)
fn settle(lines: Vec<String>, body: &[bool]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut carry: Vec<String> = Vec::new();
    let mut last: Option<usize> = None; // out 안의 마지막 본문 줄 번호
    for (k, mut line) in lines.into_iter().enumerate() {
        if !body[k] {
            out.push(line);
            continue;
        }
        let bare = strip_hidden(&line).trim().to_string();
        let marks: Vec<String> = comment().find_iter(&line).map(|m| m.as_str().to_string()).collect();
        if head().is_match(&bare) || bold_title().is_match(&bare) {
            if !marks.is_empty() {
                carry.extend(marks);
                line = strip_hidden(&line).trim_end().to_string();
            }
            out.push(line);
            last = None;
            continue;
        }
        if !marks.is_empty() && list_only().is_match(&bare) {
            match last {
                Some(i) => out[i] = add_to(&out[i], &marks),
                None => carry.extend(marks),
            }
            continue;
        }
        if bare.is_empty() || rule_line().is_match(&bare) {
            out.push(line);
            continue;
        }
        if !carry.is_empty() {
            line = add_to(&line, &carry);
            carry.clear();
        }
        out.push(line);
        last = Some(out.len() - 1);
    }
    if !carry.is_empty() {
        out.push(carry.concat());
    }
    out
}

/// AI 의 보고서·답 → 본문 출처는 숨은 표시, 목록 절은 보이는 링크, 본문에서 쓴 자료는 '참고한 자료'에 빠짐없이
pub fn hide(md: &str) -> String {
    let md = md.replace('\r', "");
    let mut out: Vec<String> = Vec::new();
    let mut body: Vec<bool> = Vec::new();
    let mut fence = false;
    let mut mode: Option<(usize, bool)> = None; // 목록 절 안이면 (제목 수준, 읽은 자료 목록인가)
    let mut used: Vec<((String, String), String)> = Vec::new(); // 본문에서 쓴 (책, 쪽) → 링크, 나온 차례
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut listed: HashSet<(String, String)> = HashSet::new();
    let mut refs_end: Option<usize> = None;
    let mut first_fence: Option<usize> = None;
    let mut refs_open = false;
    let key = |m: &Captures| (m[3].to_string(), m[4].parse::<u64>().map(|n| n.to_string()).unwrap_or_else(|_| m[4].to_string()));
    for raw_line in md.split('\n') {
        let line = p_link().replace_all(raw_line, "(#/$1/$2/$3)").into_owned();
        if line.trim_start().starts_with("```") {
            if !fence && first_fence.is_none() && line.trim_start().starts_with("```choices") {
                first_fence = Some(out.len());
            }
            fence = !fence;
            refs_open = false;
            out.push(line);
            body.push(false);
            continue;
        }
        if fence {
            out.push(line);
            body.push(false);
            continue;
        }
        let h = head().captures(&line);
        let title_of = match (&h, bold_title().captures(&line)) {
            (Some(h), _) => Some((h[1].len(), strip_hidden(&h[2]).trim().to_string())),
            (None, Some(b)) => Some((7, strip_hidden(&b[1]).trim().to_string())),
            _ => None,
        };
        let is_head = h.is_some();
        drop(h);
        let list = title_of.as_ref().and_then(|(lv, t)| list_title().captures(t).map(|c| (*lv, c[1].to_string())));
        if let Some((lv, name)) = list {
            let read = !(name.starts_with("더 읽어") || name.starts_with("찾았지만"));
            match mode {
                Some((top, _)) if lv > top => mode = Some((top, read)),
                _ => {
                    mode = Some((lv, read));
                    refs_open = name == "참고한 자료" || name == "참고 자료";
                }
            }
        } else if is_head && mode.is_some_and(|(top, _)| title_of.as_ref().is_some_and(|(lv, _)| *lv <= top)) {
            mode = None;
            refs_open = false;
        }
        let Some((_, read)) = mode else {
            let line = body_line(&line);
            for m in link().captures_iter(&line) {
                let k = key(&m);
                if seen.insert(k.clone()) {
                    used.push((k, format!("[{}](#/{}/{}/{})", &m[1], &m[2], &m[3], &m[4])));
                }
            }
            out.push(line);
            body.push(true);
            continue;
        };
        // 목록 절: 숨겨 쓴 링크는 보이게
        let line = comment()
            .replace_all(&line, |c: &Captures| {
                let found: Vec<&str> = link().find_iter(&c[0]).map(|m| m.as_str()).collect();
                if found.is_empty() { c[0].to_string() } else { found.join(", ") }
            })
            .into_owned();
        if read {
            listed.extend(link().captures_iter(&line).map(|m| key(&m)));
        }
        let filled = !line.trim().is_empty();
        out.push(line);
        body.push(false);
        if refs_open && filled {
            refs_end = Some(out.len());
        }
    }
    let missing: Vec<String> = used.iter().filter(|(k, _)| !listed.contains(k)).map(|(_, v)| format!("- {v}")).collect();
    if !missing.is_empty() {
        let (at, add) = match refs_end {
            Some(at) => (at, missing),
            None => {
                let mut block = vec![String::new(), REFS_TITLE.to_string()];
                block.extend(missing);
                block.push(String::new());
                (first_fence.unwrap_or(out.len()), block)
            }
        };
        let n = add.len();
        out.splice(at..at, add);
        body.splice(at..at, std::iter::repeat_n(false, n));
    }
    settle(out, &body).join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 웹 서재 scripts/test_study_cite.py 의 RAW 그대로.
    const RAW: &str = r##"# 행 7:54-60 본문 연구
> 한 줄 요약: 일어서신 예수님.

## 1. 본문의 자리와 배경
- 스데반의 순교는 분기점이다 ([《옥스퍼드》 537쪽](#/read/aaa/537)). 문이 열렸다 (《NIV 적용주석》 312쪽).
- 두 주석이 같다([《칼빈주석5》 288쪽](#/read/bbb/288); [《BST》 162쪽](#/read/ccc/p.162)).
- [《NAC 사도행전》 213쪽](#/read/ddd/213)은 법정 장면으로 본다.
- 흔한 오해다. <!--[《키너》 12쪽](#/read/eee/12)--> 다음 문장이다 (54절) (일반 지식).

> 칼빈: "맹수를 순간적으로 길들이셨다" — [《칼빈주석5》 289쪽](#/read/bbb/289)

**대지 1. 같은 말씀** ([《강해》 3쪽](#/read/fff/3))
- 본문 근거: 54절.

| 설교자 | 제목 |
|---|---|
| 곽선희 | [「성령 충만」](#/read/sr1/1) |
| 김 | 「자백」 | <!--[「자백」 2부분](#/read/sr2/2)-->

## 9. 더 읽어 볼 자료
- [《더 읽기》 5쪽](#/read/zzz/5)

## 참고한 자료
- [《옥스퍼드》 537쪽](#/read/aaa/537)

```choices
{"questions": [], "next": ["(《x》 1쪽)"]}
```"##;

    fn links(s: &str) -> HashSet<(String, String)> {
        let r = Regex::new(r"#/read/([\w-]+)/(\d+)").unwrap();
        r.captures_iter(s).map(|m| (m[1].to_string(), m[2].to_string())).collect()
    }

    #[test]
    fn body_has_no_visible_citation() {
        let out = hide(RAW);
        let (body, _) = out.split_once("## 9. 더 읽어 볼 자료").unwrap();
        let seen = strip_hidden(body);
        assert!(!seen.contains("#/read"), "{seen}");
        assert!(!Regex::new(r"\([^()]*\d+쪽[^()]*\)").unwrap().is_match(&seen), "{seen}");
        assert!(seen.contains("- 스데반의 순교는 분기점이다. 문이 열렸다."), "{seen}");
        assert!(seen.contains("- 두 주석이 같다."), "{seen}");
        assert!(seen.contains("- 《NAC 사도행전》은 법정 장면으로 본다."), "{seen}"); // 문장 속 이름은 남는다
        assert!(seen.contains("(54절) (일반 지식)."), "{seen}"); // 출처가 아닌 괄호는 그대로
        assert!(seen.contains("칼빈: \"맹수를 순간적으로 길들이셨다\" — 《칼빈주석5》"), "{seen}");
        assert!(seen.contains("**대지 1. 같은 말씀**\n"), "{seen}");
        assert!(seen.contains("| 곽선희 | 「성령 충만」 |"), "{seen}");
        assert!(seen.contains("| 김 | 「자백」 |"), "{seen}");
        assert!(out.contains("\"(《x》 1쪽)\"")); // 버튼 블록은 손대지 않는다
        assert!(out.contains("<!--《NIV 적용주석》 312쪽-->")); // 링크 없는 괄호 출처도 숨긴다
    }

    #[test]
    fn pairs_stay_on_the_same_line() {
        let out = hide(RAW);
        let line = |word: &str| out.lines().find(|l| l.contains(word)).unwrap_or_else(|| panic!("{word}\n{out}")).to_string();
        assert!(line("분기점").contains("#/read/aaa/537"));
        assert!(line("두 주석").contains("#/read/bbb/288"));
        assert!(line("두 주석").contains("#/read/ccc/162")); // p.162 → 162
        assert!(line("법정 장면").contains("#/read/ddd/213"));
        assert!(line("흔한 오해").contains("#/read/eee/12"));
        assert!(line("흔한 오해").contains("흔한 오해다 <!--[《키너》 12쪽](#/read/eee/12)-->."), "{}", line("흔한 오해")); // 마침표 앞으로
        assert!(line("맹수").contains("#/read/bbb/289"));
        assert!(line("본문 근거").contains("#/read/fff/3")); // 제목 줄의 표시는 다음 줄로
        assert!(line("곽선희").ends_with('|'));
        assert!(line("| 김").ends_with('|'));
    }

    #[test]
    fn all_used_sources_listed_with_links() {
        let out = hide(RAW);
        let (body, refs) = out.split_once("## 9. 더 읽어 볼 자료").unwrap();
        assert!(refs.contains("#/read/zzz/5"));
        let list = refs.split_once("## 참고한 자료").unwrap().1.split("```").next().unwrap();
        let listed = links(&strip_hidden(list));
        assert!(links(body).is_subset(&listed), "{:?}", links(body).difference(&listed).collect::<Vec<_>>());
        assert_eq!(out.matches("#/read/aaa/537)").count(), 2); // 이미 있는 것은 또 넣지 않는다
        assert!(refs.contains("- [《NAC 사도행전》 213쪽](#/read/ddd/213)"));
        assert!(out.rfind("#/read/ddd/213)").unwrap() < out.find("```choices").unwrap());
    }

    #[test]
    fn stable_and_missing_list_created() {
        let out = hide(RAW);
        assert_eq!(hide(&out), out);
        let a = hide("답이다 ([《A》 3쪽](#/read/a/3)).\n\n```choices\n{}\n```");
        assert_eq!(a.split('\n').next().unwrap(), "답이다 <!--[《A》 3쪽](#/read/a/3)-->.");
        assert!(a.contains("## 참고한 자료\n- [《A》 3쪽](#/read/a/3)"));
        assert!(a.find("## 참고한 자료").unwrap() < a.find("```choices").unwrap());
        assert!(!hide("출처 없는 답이다.").contains("참고한 자료"));
    }

    #[test]
    fn papers_list_kept_visible() {
        let md = "## 2. 쟁점\n홍길동은 다르게 본다 ([홍길동, 「제목」, 《구약논단》 37(2), 156쪽](#/read/pa1/3)).\n## 6. 읽은 논문 목록과 빈틈\n### 읽은 논문\n- 홍길동, 「제목」 (2020): 150-170. <!--[156쪽](#/read/pa1/3)-->\n### 찾았지만 읽지 못한 논문\n- 없음";
        let out = hide(md);
        assert!(out.contains("- 홍길동, 「제목」 (2020): 150-170. [156쪽](#/read/pa1/3)"), "{out}");
        assert!(!out.contains("## 참고한 자료"));
        assert!(!strip_hidden(out.split("## 6.").next().unwrap()).contains("#/read"));
    }

    #[test]
    fn page_prefix_and_server_address() {
        // 링크 쪽 앞의 'p.' 와 밖의 AI 가 쓰는 서재 주소를 바로잡는다
        let out = hide("## 참고한 자료\n- [a](#/read/pa0123456789/p.3) [b](#/read/abc/p 12) (#/read/x/pp) [e](#/plan/x/p.3)");
        assert_eq!(out, "## 참고한 자료\n- [a](#/read/pa0123456789/3) [b](#/read/abc/12) (#/read/x/pp) [e](#/plan/x/p.3)");
        let out = hide("말이다 ([《A》 3쪽](https://theology.hahadark-media.workers.dev/#/read/a/3)).");
        assert!(out.starts_with("말이다 <!--[《A》 3쪽](#/read/a/3)-->."), "{out}");
        assert_eq!(strip_hidden("가 <!--a -> b -- c--> 나 <!--x-->다"), "가 나다");
    }
}
