// app.js — 신학 서재 화면(성경 보기·검색·소논문·자료 출처).
// 성경 보기 화면은 layout.js 의 패널 시스템을 쓴다(자유 배치·여러 자료·글 서식).
// 최초 두 줄은 dev-mock.js(브라우저) 또는 실제 Tauri 가 채운 window.__TAURI__ 를 쓴다.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
// 아이콘(icons.js). 없으면 빈 문자열이라 화면이 깨지지 않는다.
const ic = (n, s) => (window.Icon ? window.Icon(n, s) : '');

const state = {
  books: [], versions: [], vers: [], bk: 44, ch: 1,
  curVerse: null,          // 현재(연동) 구절
  sel: new Set(), last: null,
  notes: [], comm: null,   // 연동 주석 캐시
  parseRow: [],            // 연동 원전 분해 캐시
  rows: [],                // 연동 본문 캐시
  url: null,
  view: 'bible',           // 열려 있는 화면 탭
  // 패널별 캐시
  panelData: {},
};

// ---- 마지막 화면 상태(책·장·절·번역본·열린 탭) 저장·복원(localStorage theolib.ui.v1)
function saveView() {
  UIStore.write({ lastView: { bk: state.bk, ch: state.ch, curVerse: state.curVerse, vers: [...state.vers], view: state.view } });
}
function restoreView() {
  const lv = UIStore.read().lastView;
  if (!lv) return;
  const b = state.books.find((x) => x.n === lv.bk) || state.books[0];
  if (b) state.bk = b.n;
  const ch = Math.min(lv.ch || 1, (state.books.find((x) => x.n === state.bk) || {}).ch || 1);
  state.ch = Math.max(1, ch);
  if (Array.isArray(lv.vers)) state.vers = lv.vers.filter((id) => state.versions.some((v) => v.id === id));
  if (lv.curVerse != null) state.curVerse = lv.curVerse;
  if (lv.view && ['bible', 'search', 'articles', 'settings', 'sources'].includes(lv.view)) state.view = lv.view === 'sources' ? 'settings' : lv.view;
}
const fmtB = (n) => (n > 1048576 ? (n / 1048576).toFixed(1) + ' MB' : Math.ceil(n / 1024) + ' KB');
// 날짜 표시: ISO·'YYYY-MM-DD HH:MM' 을 '2026-11-21 22:11' 꼴로 다듬는다.
function fmtWhen(s) {
  const t = String(s || '').trim();
  if (!t) return '';
  const m = t.match(/^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2}))?/);
  if (m) return m[4] ? `${m[1]}-${m[2]}-${m[3]} ${m[4]}:${m[5]}` : `${m[1]}-${m[2]}-${m[3]}`;
  return t;
}
const bookName = (n) => (state.books.find((b) => b.n === n) || {}).name || n;

// ============================================================ 탭 전환
document.querySelectorAll('#tabs button[data-view]').forEach((b) => (b.onclick = () => showView(b.dataset.view)));
// 화면 전환. v='sources' 는 예전 이름이라 설정의 자료 갈래로 잇는다.
// 두 번째 인자(tab)로 설정의 특정 갈래를 바로 열 수 있다.
function showView(v, tab) {
  if (v === 'sources') { showView('settings', 'data'); return; }
  document.querySelectorAll('#tabs button[data-view]').forEach((b) => b.classList.toggle('on', b.dataset.view === v));
  document.querySelectorAll('main > section').forEach((s) => (s.hidden = s.id !== 'view-' + v));
  state.view = v;
  if (v === 'settings') {
    // 설정은 자기 갈래를 스스로 고르고 그린다(자료 갈래는 Settings 가 loadSources 를 부른다).
    if (window.Settings) Settings.show(tab);
  }
  if (v === 'study' && window.Study) Study.show();
  if (v === 'plan' && window.PlanHost) PlanHost.show();
  if (v === 'articles') loadArticles();
  if (v === 'search') { idxNote(); if (!$('#results').firstChild) renderSearchEmpty(); }
  saveView();
}
// 다른 파일(settings.js·study.js)이 화면을 열고 갈래로 갈 수 있게 내놓는다.
window.AppShowView = showView;

// ============================================================ 자료 출처 (다른 작업자가 고침 — 그대로 둠)
const FILENAMES = { 'bible-ko': '한국어 성경 번역본', 'bible-en': '영어 성경 번역본', 'bible-etc': '그 밖의 번역본(원어 본문 등)', orig: '원어 번호 본문·원전 분해·원어 사전 2종', comm: '주석 6종·소논문' };
async function loadSources() {
  const list = await invoke('sources');
  const box = $('#srclist');
  box.innerHTML = list.length ? '' : '<p class="muted">설치된 출처가 없습니다.</p>';
  $('#firstrun').hidden = list.length > 0;
  // 받은 자료 요약 카드에 쓸 최신 상태(항목 + 마지막 갱신 시각)
  // bundle = 묶음(선언 파일)으로 설치된 파일 수. 항목 0건이어도 묶음이 있으면 카드 문구를 바꿔 쓴다.
  itemState.bundle = list.reduce((a, s) => a + ((s.installed || []).length), 0);
  if (list.length) {
    itemState.received = { items: list[0].items || [], updated: (list[0].decl && list[0].decl.updated) || '' };
  } else {
    itemState.received = { items: [], updated: '' };
  }
  renderGotCard();
  // 내장 기본 자료(저작권 만료) 설치 상태
  try {
    const fs = await invoke('free_status');
    const fsbox = $('#freestatus');
    fsbox.hidden = !fs.installed;
    if (fs.installed) $('#freestatus-label').textContent = '기본 자료(저작권 만료) 설치됨';
    // 이미 설치돼 있으면 [기본 자료 받기] 단추(와 그 줄)를 숨긴다.
    const freeBtn = $('#freebtn');
    if (freeBtn) {
      const freeRow = freeBtn.closest('.row');
      if (freeRow) freeRow.hidden = !!fs.installed; else freeBtn.hidden = !!fs.installed;
    }
  } catch (_) { $('#freestatus').hidden = true; }
  for (const s of list) {
    const d = document.createElement('div');
    d.className = 'src-row';
    const total = s.decl.files.filter((f) => s.installed.includes(f.id)).reduce((a, f) => a + f.db_bytes, 0) + (s.items || []).reduce((a, r) => a + r.db_bytes, 0);
    const ni = (s.items || []).length;
    const name = (s.sources || []).map((x) => x.origin || x.title || '자료 출처').join(' + ') || s.origin || '자료 출처';
    const chips = (s.installed || []).map((i) => `<span class="chip chip-sm">${esc(FILENAMES[i] || i)}</span>`).join('') +
      (ni ? `<span class="chip chip-sm">받은 항목 ${ni}개</span>` : '');
    const when = fmtWhen(s.decl.updated);
    const facts = ['푼 크기 ' + fmtB(total), when ? '받은 날짜 ' + when : ''].filter(Boolean).join(' · ');
    d.innerHTML = `<div class="src-main"><div class="src-name">${esc(name)}</div><div class="src-meta">${chips}<span class="src-facts">${esc(facts)}</span></div></div>`;
    const acts = document.createElement('div');
    acts.className = 'src-acts';
    const sync = Object.assign(document.createElement('button'), { textContent: '갱신 확인' });
    sync.type = 'button'; sync.className = 'btn';
    const rm = Object.assign(document.createElement('button'), { textContent: '삭제' });
    rm.type = 'button'; rm.className = 'btn btn-danger';
    sync.onclick = async () => run(async () => { $('#progress').hidden = false; const u = await invoke('sync_source'); msg(u.length ? '갱신: ' + u.join(', ') : '바뀐 파일이 없습니다.'); await boot(); });
    rm.onclick = async () => { if (!(await confirm('이 출처의 받은 자료와 검색 색인을 모두 지웁니다. 계속할까요?'))) return; await run(async () => { await invoke('remove_source'); msg('지웠습니다.'); await boot(); loadSources(); }); };
    acts.append(sync, rm);
    d.append(acts);
    box.append(d);
  }
}
const msg = (t, err) => { const m = $('#srcmsg'); if (!m) return; m.textContent = t; m.className = err ? 'err' : 'muted'; };
async function run(f) { try { await f(); } catch (x) { msg(String(x), true); } finally { $('#progress').hidden = true; } }
// 주소 칸은 잠가 두고 [편집]을 눌렀을 때만 고칠 수 있게 한다(브라우저 비밀번호 자동 채움 사고 방지).
function lockUrlInput(on) {
  const i = $('#srcurl');
  if (!i) return;
  i.readOnly = on;
  const b = $('#srcedit');
  if (b) b.textContent = on ? '편집' : '잠금';
  if (!on) i.focus();
}
$('#srcedit').onclick = () => lockUrlInput(!$('#srcurl').readOnly);
// 칸에서 초점이 빠지면 다시 잠근다.
$('#srcurl').addEventListener('blur', () => lockUrlInput(true));
$('#updedit').onclick = () => { const i = $('#updtoken'); i.readOnly = !i.readOnly; $('#updedit').textContent = i.readOnly ? '편집' : '잠금'; if (!i.readOnly) i.focus(); };
$('#updtoken').addEventListener('blur', () => { $('#updtoken').readOnly = true; $('#updedit').textContent = '편집'; });
lockUrlInput(true);
$('#srcshow').onclick = () => { const i = $('#srcurl'); i.type = i.type === 'password' ? 'text' : 'password'; };
const KIND = { bible: '번역본', code: '원어 번호 본문', lex: '사전', comm: '주석' };

// ---- 항목 숨기기 (화면에서만 끔, 지우지 않고 localStorage theolib.ui.v1 에 키만 저장)
// 숨김 키는 코어와 맞춘다: v:<번역본/원어 id>, d:<사전 id>, s:<주석 시리즈 id>
function hiddenList() {
  const arr = (window.UIStore && window.UIStore.read().hiddenItems) || [];
  return Array.isArray(arr) ? arr : [];
}
// 화면의 숨김 목록을 코어에 전달(검색 결과에서도 빠지게)
function syncHidden() { return invoke('set_hidden', { hidden: hiddenList() }).catch(() => {}); }
function isHidden(key) { return hiddenList().includes(key); }
function setHidden(key, on) {
  const set = new Set(hiddenList());
  if (on) set.add(key); else set.delete(key);
  window.UIStore.write({ hiddenItems: [...set] });
  syncHidden();
}
// 항목(ItemRec) → 숨김 키. name 이 번역본 id·사전 id·시리즈 id 역할을 한다.
function itemHiddenKey(f) {
  if (!f) return null;
  if (f.kind === 'bible' || f.kind === 'code') return 'v:' + f.name;
  if (f.kind === 'lex') return 'd:' + f.name;
  if (f.kind === 'comm') return 's:' + (f.series || f.name);
  return null;
}
const DEFAULT_NAMES = ['개역개정', '개역한글', '새번역', 'ESV', 'NIV2011', 'KJV1769'];
const itemState = { url: null, files: [], sel: new Set(), sort: 'default', dir: 1, q: '', installed: [], filter: 'all', collapsed: {}, expanded: {}, focusKind: null, focusGroup: null, anchorId: null, received: { items: [], updated: '' }, bundle: 0 };
async function previewUrl(url) {
  msg('선언 파일을 확인하는 중…');
  let d;
  try { d = await invoke('preview_source', { url }); } catch (x) {
    if (url === state.freeUrl && /404/.test(String(x))) { msg('기본 자료가 아직 준비되지 않았습니다.', true); return; }
    throw x;
  }
  msg('');
  state.url = url;
  if (d.layout === 'items') { if (d.size) msg(`압축 파일 목록을 읽었습니다(받은 바이트 ${fmtB(d.fetched)} / 전체 ${fmtB(d.size)}).`); return showItems(d, url); }
  $('#itemsbox').innerHTML = '';
  const p = $('#srcpreview');
  p.innerHTML = `<div class="note"><b>${esc(d.title || d.origin || '자료 출처')}</b><div class="muted">${esc(d.updated)}</div><div class="muted">${esc(d.note)}</div></div>`;
  for (const f of d.files) {
    const l = document.createElement('label');
    l.className = 'file';
    l.innerHTML = `<input type="checkbox" checked value="${esc(f.id)}"> <span>${esc(FILENAMES[f.id] || f.id)} (${esc(f.id)})</span> <span class="muted">${fmtB(f.bytes)} 받기 · 풀면 ${fmtB(f.db_bytes)}</span>`;
    p.append(l);
  }
  const go = Object.assign(document.createElement('button'), { textContent: '받기' });
  go.onclick = () => run(async () => {
    const files = [...p.querySelectorAll('input:checked')].map((i) => i.value);
    if (!files.length) return msg('받을 파일을 고르세요.', true);
    $('#progress').hidden = false;
    msg('받는 중… (중간에 끊겨도 다시 누르면 이어받습니다)');
    await invoke('add_source', { url: state.url, files });
    $('#srcurl').value = ''; state.url = null; p.innerHTML = '';
    msg('받기를 마쳤습니다. 검색 색인은 백그라운드에서 만드는 중입니다(성경 보기는 바로 쓸 수 있습니다).');
    await boot(); loadSources();
  });
  p.append(go);
}
// 확인한 뒤에는 주소 칸을 다시 잠근다(주소는 previewUrl 이 변수로 들고 간다).
$('#srccheck').onclick = () => run(async () => { const url = $('#srcurl').value.trim(); if (url) await previewUrl(url); }).then(() => lockUrlInput(true));
// 설정 화면(settings.js)이 같은 자료 흐름을 그대로 쓰도록 내놓는다.
// 주소는 화면·입력간에 남기지 않고 변수로만 넘긴다.
window.AppPreviewUrl = previewUrl;
window.AppLoadSources = loadSources;
// 설정 화면에서 서재 자료 목록을 불렀을 때 묶음을 모두 펼쳐 두면 목록이 바로 보인다.
window.AppExpandItems = () => {
  if (!itemState.files || !itemState.files.length) return;
  itemState.expanded = {};
  for (const g of GROUPS) itemState.expanded[groupExpandKey(g.key)] = true;
  drawItems();
};
$('#freebtn').onclick = () => run(async () => { state.freeUrl = await invoke('free_url'); await previewUrl(state.freeUrl); });
$('#free-reinstall').onclick = () => run(async () => {
  $('#progress').hidden = false;
  msg('기본 자료를 다시 설치하는 중…');
  await invoke('reinstall_free');
  msg('기본 자료를 다시 설치했습니다.');
  await boot(); await loadSources();
});
$('#cancel').onclick = () => invoke('cancel_download');

// ---- 파일로 추가(자료 파일 .bdb .sdb .dct .cdb): 같은 항목 목록 화면, 출처 "내 파일"
async function handlePaths(paths) {
  if (!paths || !paths.length) return;
  showView('sources');
  await run(async () => {
    msg('파일을 확인하는 중…');
    const r = await invoke('scan_local', { paths });
    if (r.declaration) { msg(''); state.url = r.declaration; return previewUrl(r.declaration); }
    const ok = r.items.filter((i) => !i.skip), bad = r.items.filter((i) => i.skip);
    if (!r.items.length) return msg('가져올 수 있는 자료 파일(.bdb .sdb .dct .cdb)이 없습니다.', true);
    const src = await invoke('sources');
    itemState.installed = src.length ? src[0].items || [] : [];
    itemState.received = { items: src.length ? src[0].items || [] : [], updated: (src.length && src[0].decl && src[0].decl.updated) || '' };
    itemState.local = true; itemState.rawLocal = ok;
    itemState.files = ok.map((i) => ({ ...i, license: i.desc, sha256: '' }));
    itemState.sel = new Set(itemState.files.map((f) => f.id)); itemState.q = ''; itemState.sort = 'default'; itemState.dir = 1; itemState.filter = 'all'; itemState.collapsed = {}; itemState.expanded = {};
    $('#srcpreview').innerHTML = `<div class="note"><b>내 파일</b> <span class="muted">${ok.length}개 인식</span>${bad.length ? `<div class="err">건너뜀 ${bad.length}개: ${bad.map((b) => esc(b.name + ' (' + b.skip + ')')).join(', ')}</div>` : ''}</div>`;
    msg(`${ok.length}개를 인식했습니다.`);
    drawItems();
  });
}
function drawLocalButtons() {
  const { files, sel } = itemState;
  $('#itgo').textContent = '선택한 파일 가져오기';
  $('#itgo').onclick = () => run(async () => {
    const chosen = files.filter((f) => sel.has(f.id));
    if (!chosen.length) return msg('가져올 항목을 고르세요.', true);
    const dup = chosen.filter((f) => statusOf(f) === '받음');
    let replace = false;
    if (dup.length) replace = await confirm(`이미 있는 항목 ${dup.length}개(${dup.slice(0, 3).map((d) => d.name).join(', ')}…)를 바꿉니다. [확인]=바꾸기, [취소]=건너뛰기`);
    $('#progress').hidden = false;
    const [done, skipped] = await invoke('import_local', { items: chosen.map(({ license, sha256, ...rest }) => rest), replace });
    msg(`가져왔습니다 ${done.length}개${skipped.length ? `, 건너뜀 ${skipped.length}개` : ''}. 검색 색인은 백그라운드에서 만드는 중입니다.`);
    itemState.local = false; $('#itemsbox').innerHTML = ''; $('#srcpreview').innerHTML = '';
    await boot(); await loadSources();
  });
  $('#itdel').onclick = () => run(async () => {
    const ids = files.filter((f) => sel.has(f.id) && statusOf(f) === '받음').map((f) => f.id);
    if (!ids.length) return msg('삭제할 항목을 고르세요.', true);
    if (!(await confirm(`${ids.length}개 항목을 지웁니다. 계속할까요?`))) return;
    await invoke('remove_items', { ids }); msg('지웠습니다.'); await boot(); await loadSources(); drawItems();
  });
}
$('#pickfiles').onclick = async () => handlePaths(await invoke('pick_paths', { folder: false }));
$('#pickfolder').onclick = async () => handlePaths(await invoke('pick_paths', { folder: true }));
listen('tauri://drag-drop', (ev) => handlePaths(ev.payload && ev.payload.paths));

// ---- 항목별 받기: 종류별 상자(카드), 칩/타일, 영역·Shift·상자 선택
let itemFrontier = []; // 화면에 그려진 타일 순서(id) → Shift 범위 선택
async function showItems(d, url) {
  d.files = (d.files || []).filter((f) => !f.skip);
  $('#srcpreview').innerHTML = `<div class="note"><b>${esc(d.title || d.origin || '자료 출처')}</b> <span class="muted">${esc(d.origin)}</span><div class="muted">${esc(d.updated)} ${esc(d.note)}</div>${(d.links || []).map((l) => `<div><span>${esc(l.title || l.url)}</span> <button data-link="${esc(l.url)}">추가</button></div>`).join('')}</div>`;
  $('#srcpreview').querySelectorAll('button[data-link]').forEach((b) => (b.onclick = () => run(async () => previewUrl(b.dataset.link))));
  const src = await invoke('sources');
  itemState.installed = src.length ? src[0].items || [] : [];
  itemState.received = { items: src.length ? src[0].items || [] : [], updated: (src.length && src[0].decl && src[0].decl.updated) || '' };
  itemState.local = false; itemState.url = url; itemState.files = d.files; itemState.q = ''; itemState.sort = 'default'; itemState.dir = 1;
  itemState.filter = 'all'; itemState.collapsed = {}; itemState.expanded = {}; itemState.focusKind = null; itemState.anchorId = null;
  itemState.sel = new Set(d.files.filter(defaultSelected).map((f) => f.id));
  drawItems();
}
// 기본 선택: default 힌트를 따르되, 주석(kind=comm)은 크기와 무관하게 기본 선택.
function defaultSelected(f) {
  if (statusOf(f) === '받음') return false;
  if (f.kind === 'comm') return true;
  if (f.default != null) return !!f.default;
  return f.kind === 'bible' ? DEFAULT_NAMES.includes(f.name) : true;
}
function statusOf(f) {
  if (itemState.local) return itemState.installed.some((x) => x.id === f.id) ? '받음' : '안 받음'; const r = itemState.installed.find((x) => x.id === f.id); return !r ? '안 받음' : r.sha256 === f.sha256 ? '받음' : '새 판 있음'; }
// 검색어·빠른 거르기 단추를 반영해 화면에 보여줄 항목만 골라낸다.
function visibleFiles() {
  const { files, q, filter } = itemState;
  const ql = q.trim().toLowerCase();
  return files.filter((f) => {
    if (ql && !(f.name + ' ' + f.grp + ' ' + (KIND[f.kind] || '') + ' ' + (f.license || '')).toLowerCase().includes(ql)) return false;
    const st = statusOf(f);
    if (filter === 'have' && st !== '받음') return false;
    if (filter === 'none' && st !== '안 받음') return false;
    if (filter === 'new' && st !== '새 판 있음') return false;
    return true;
  });
}
// 큰 묶음 정의: 역본(bible) / 원어(code+lex) / 주석(comm). 화면은 이 3묶음으로 단순화한다.
const GROUPS = [
  { key: 'bible', label: '역본', kinds: ['bible'] },
  { key: 'orig', label: '원어', kinds: ['code', 'lex'] },
  { key: 'comm', label: '주석', kinds: ['comm'] },
];
function groupKeyOf(f) {
  if (f.kind === 'bible') return 'bible';
  if (f.kind === 'code' || f.kind === 'lex') return 'orig';
  if (f.kind === 'comm') return 'comm';
  return 'other';
}
function groupExpandKey(key) { return 'g:' + key; }
// 주석 시리즈 id(comm:<series> 또는 comm:<series>:<bk>) → 시리즈 부분
function seriesOfId(id) {
  const rest = String(id).slice('comm:'.length);
  const m = rest.match(/^(.*):(\d+)$/);
  return m ? m[1] : rest;
}
// 큰 묶음 안 하위 구역. 역본=언어별, 원어=번호 본문·사전, 주석=시리즈별 한 줄.
function groupSubs(key, items) {
  if (key === 'bible') {
    const out = [];
    for (const grp of ['한국어', '영어', '원어', '외국어']) {
      const arr = items.filter((f) => f.grp === grp);
      if (arr.length) out.push({ key: 'bible:' + grp, label: grp + ' 번역본', grp, items: arr, series: null });
    }
    const etc = items.filter((f) => !['한국어', '영어', '원어', '외국어'].includes(f.grp));
    if (etc.length) out.push({ key: 'bible:기타', label: '기타 번역본', items: etc, series: null });
    return out;
  }
  if (key === 'orig') {
    const out = [];
    const codes = items.filter((f) => f.kind === 'code');
    if (codes.length) out.push({ key: 'code', label: '원어 번호 본문', items: codes, series: null });
    const lexs = items.filter((f) => f.kind === 'lex');
    if (lexs.length) out.push({ key: 'lex', label: '원어 사전', items: lexs, series: null });
    return out;
  }
  if (key === 'comm') {
    const out = []; const seen = new Set();
    for (const f of items) {
      if (isSplit(f)) {
        const sid = f.series;
        if (seen.has(sid)) continue;
        seen.add(sid);
        out.push({ key: 'series:' + sid, label: f.series_name || String(f.name).split(' · ')[0], series: sid, items: items.filter((x) => isSplit(x) && x.series === sid) });
      } else {
        out.push({ key: 'comm:' + f.id, label: f.name, series: null, items: [f], single: true });
      }
    }
    return out;
  }
  return [];
}
function tileHtml(f, inSeries) {
  const key = inSeries ? null : itemHiddenKey(f);
  const hid = key && isHidden(key);
  const on = itemState.sel.has(f.id);
  const st = statusOf(f);
  const stCls = st === '받음' ? 'st-have' : st === '새 판 있음' ? 'st-new' : '';
  const stTxt = st === '받음' ? '✓ 받음' : st === '새 판 있음' ? '새 판 있음' : '';
  const grpSel = itemState.local && f.kind === 'bible'
    ? `<select class="it-grp" data-grp="${esc(f.id)}">${['한국어', '영어', '원어', '외국어'].map((g) => `<option ${g === f.grp ? 'selected' : ''}>${g}</option>`).join('')}</select>`
    : '';
  const grp = f.kind === 'bible' && !grpSel ? `<span class="it-grp muted">${esc(f.grp)}</span>` : '';
  return `<button type="button" class="it-tile${on ? ' on' : ''}${hid ? ' hidden' : ''}" data-id="${esc(f.id)}" data-kind="${esc(f.kind)}">
    <span class="it-tile-top"><span class="it-name">${esc(inSeries ? f.book : f.name)}</span>${key ? `<span class="it-hide" role="button" data-key="${esc(key)}" data-on="${hid ? 0 : 1}" title="${hid ? '화면에 다시 보이기' : '화면에서만 숨기기 (지우지 않음)'}">${hid ? '보이기' : '숨기기'}</span>` : ''}</span>
    <span class="it-tile-meta">${grpSel}${grp}${stTxt ? `<span class="it-status ${stCls}">${stTxt}</span>` : ''}<span class="it-bytes muted">${fmtB(f.bytes)}</span></span>
    ${f.license ? `<span class="it-license muted">${esc(f.license)}</span>` : ''}
    <span class="it-progress"></span>
  </button>`;
}
// ── 책별로 나눠 받는 주석 시리즈: 시리즈 타일 하나 + 펼치면 구약/신약 책 타일 ──
const isSplit = (f) => f.kind === 'comm' && !!f.series && f.bk != null;
function idsOf(id) {
  if (!String(id).startsWith('series:')) return [id];
  const sid = id.slice(7);
  return visibleFiles().filter((f) => isSplit(f) && f.series === sid).map((f) => f.id);
}
const allSelected = (ids) => ids.length > 0 && ids.every((x) => itemState.sel.has(x));
function seriesHtml(sid, vis) {
  const all = itemState.files.filter((f) => isSplit(f) && f.series === sid);
  const head = all[0];
  const name = head.series_name || String(head.name).split(' · ')[0];
  const ids = vis.map((f) => f.id);
  const nOn = vis.filter((f) => itemState.sel.has(f.id)).length;
  const onBytes = vis.filter((f) => itemState.sel.has(f.id)).reduce((a, f) => a + f.bytes, 0);
  const st = all.map(statusOf), have = st.filter((s) => s !== '안 받음').length;
  const stTxt = !have ? '' : st.some((s) => s === '새 판 있음') ? '새 판 있음' : have === all.length ? '✓ 받음' : `${have}책 받음`;
  const stCls = stTxt === '새 판 있음' ? 'st-new' : stTxt ? 'st-have' : '';
  const open = !!(itemState.expanded && itemState.expanded[sid]);
  const key = itemHiddenKey(head), hid = key && isHidden(key);
  const tileOn = allSelected(ids);
  const total = head.series_bytes != null ? head.series_bytes : all.reduce((a, f) => a + f.bytes, 0);
  let h = `<button type="button" class="it-tile it-series${tileOn ? ' on' : ''}${hid ? ' hidden' : ''}" data-id="series:${esc(sid)}" data-kind="comm">
    <span class="it-tile-top"><span class="it-name">${esc(name)}</span><span class="it-sexp" role="button" data-sid="${esc(sid)}" title="책별로 펼치기·접기">${open ? ic('chevron-down', 12) + ' 책 접기' : ic('chevron-right', 12) + ' 책 고르기'}</span>${key ? `<span class="it-hide" role="button" data-key="${esc(key)}" data-on="${hid ? 0 : 1}" title="${hid ? '화면에 다시 보이기' : '화면에서만 숨기기 (지우지 않음)'}">${hid ? '보이기' : '숨기기'}</span>` : ''}</span>
    <span class="it-tile-meta">${all.length}/66책 · 고른 ${nOn}책<span class="it-bytes muted">${fmtB(onBytes)} / ${fmtB(total)}</span>${stTxt ? `<span class="it-status ${stCls}">${stTxt}</span>` : ''}</span>
    <span class="it-progress"></span>
  </button>`;
  if (open) {
    const sec = (lab, arr0) => { const arr = [...arr0].sort((x, y) => x.bk - y.bk); return arr.length ? `<div class="it-sub it-bookset"><div class="it-subh">${lab} <span class="muted">${arr.length}</span></div><div class="it-tiles">${arr.map((f) => tileHtml(f, true)).join('')}</div></div>` : ''; };
    h += `<div class="it-books" style="grid-column:1/-1">${sec('구약', vis.filter((f) => f.bk >= 1 && f.bk <= 39))}${sec('신약', vis.filter((f) => f.bk >= 40))}${sec('공통', vis.filter((f) => f.bk < 1))}</div>`;
  }
  return h;
}
function tilesHtml(items) {
  const out = [], seen = new Set();
  for (const f of items) {
    if (!isSplit(f)) { out.push(tileHtml(f)); continue; }
    if (seen.has(f.series)) continue;
    seen.add(f.series);
    out.push(seriesHtml(f.series, items.filter((x) => isSplit(x) && x.series === f.series)));
  }
  return out.join('');
}
// 종류·분류·시리즈를 아우르는 접힌 요약 줄 목록을 만든다.
// 큰 묶음 통계: 항목 수(주석은 시리즈 수), 고른 수/전체, 고른 용량, 받음 수.
function groupStat(g) {
  const items = g.items;
  const nOn = items.filter((f) => itemState.sel.has(f.id)).length;
  const selBytes = items.filter((f) => itemState.sel.has(f.id)).reduce((a, f) => a + f.bytes, 0);
  const have = items.filter((f) => statusOf(f) !== '안 받음').length;
  if (g.key === 'comm') {
    const totalS = g.subs.length;
    const onS = g.subs.filter((s) => s.items.every((f) => itemState.sel.has(f.id))).length;
    return { n: totalS, nOn: onS, total: totalS, selBytes, have, unit: '시리즈', haveUnit: '책', tick: onS === 0 ? 'off' : (onS === totalS ? 'on' : 'part') };
  }
  const tick = nOn === 0 ? 'off' : (nOn === items.length ? 'on' : 'part');
  return { n: items.length, nOn, total: items.length, selBytes, have, unit: '항목', haveUnit: '개', tick };
}
// 하위 구역 하나(작은 제목 + 타일). 주석 시리즈는 시리즈 타일(펼치면 책)로 그린다.
function subHtml(sub) {
  const isSeries = sub.series != null && sub.items.length > 0 && isSplit(sub.items[0]);
  if (isSeries) return seriesHtml(sub.series, sub.items);
  const kind = sub.items[0] ? sub.items[0].kind : '';
  if (sub.single && sub.items.length === 1) return `<div class="it-tiles" data-kind="${kind}">${tileHtml(sub.items[0])}</div>`;
  return `<div class="it-sub"><div class="it-subh">${esc(sub.label)} <span class="muted">${sub.items.length}</span></div><div class="it-tiles" data-kind="${kind}">${tilesHtml(sub.items)}</div></div>`;
}
// 큰 묶음 하나(머리 + 몸통). 머리에 이름·항목 수·고른 수/전체·고른 용량·모두 선택/해제·접기.
function groupHtml(g, expanded) {
  const st = groupStat(g);
  const allOn = st.nOn === st.total && st.total > 0;
  const gk = groupExpandKey(g.key);
  return `<div class="it-group" data-kind="${esc(g.key)}" data-gkey="${esc(g.key)}">
    <div class="it-group-head" tabindex="0">
      <button type="button" class="it-cbox ${st.tick}" data-gkey="${esc(g.key)}" title="이 묶음 전체를 고르거나 해제"></button>
      <button type="button" class="it-row-exp" data-gkey="${esc(g.key)}" aria-expanded="${expanded}" title="펼치기·접기">${expanded ? ic('chevron-down', 14) : ic('chevron-right', 14)}</button>
      <span class="it-row-name">${esc(g.label)}</span>
      <span class="it-group-count muted">${st.n}${st.unit}</span>
      <span class="it-row-meta muted">고른 ${st.nOn}/${st.total} · 고른 용량 ${fmtB(st.selBytes)} · 받음 ${st.have}${st.haveUnit}</span>
      <span class="spacer"></span>
      <button type="button" class="it-selall" data-gkey="${esc(g.key)}">${allOn ? '해제' : '모두 선택'}</button>
    </div>
    <div class="it-group-body"${expanded ? '' : ' hidden'}>${g.subs.map(subHtml).join('')}</div>
  </div>`;
}
// ── 받은 자료 요약 카드 (이미 받은 항목을 한눈에) ──
// 받은 항목(ItemRec 목록) → 칩 목록. 역본·원어 항목은 하나씩, 주석은 시리즈로 묶어 "시리즈명 N책".
function buildGotChips(items) {
  const chips = [];
  const seriesMap = new Map();
  for (const it of items || []) {
    if (it.kind === 'comm') {
      const sid = seriesOfId(it.id);
      if (!seriesMap.has(sid)) seriesMap.set(sid, { name: gotSeriesName(sid, it), items: [] });
      seriesMap.get(sid).items.push(it);
    } else {
      chips.push({ key: it.id, label: it.name, bytes: it.db_bytes || it.bytes, ids: [it.id], type: 'item' });
    }
  }
  for (const [sid, g] of seriesMap) {
    const n = g.items.length;
    const bytes = g.items.reduce((a, i) => a + (i.db_bytes || i.bytes), 0);
    chips.push({ key: sid, label: `${g.name} ${n}책`, bytes, ids: g.items.map((i) => i.id), type: 'series' });
  }
  return chips;
}
function gotSeriesName(sid, fallbackItem) {
  const f = (itemState.files || []).find((x) => isSplit(x) && x.series === sid);
  if (f && f.series_name) return f.series_name;
  if (f) return String(f.name).split(' · ')[0];
  return String(fallbackItem.name).split(' · ')[0];
}
// 칩의 상태: 선언의 sha256 과 다르면 '새 판 있음', 아니라면 받음(최신).
function gotStatus(ids) {
  const files = itemState.files || [];
  const recs = (itemState.received && itemState.received.items) || [];
  for (const id of ids) {
    const inst = recs.find((i) => i.id === id);
    const decl = files.find((f) => f.id === id);
    if (inst && decl && decl.sha256 && inst.sha256 !== decl.sha256) return '새 판';
  }
  return '최신';
}
function renderGotCard() {
  const box = $('#gotbox');
  if (!box) return;
  const rec = itemState.received || { items: [], updated: '' };
  const items = rec.items || [];
  const totalBytes = items.reduce((a, i) => a + (i.db_bytes || i.bytes), 0);
  const chips = buildGotChips(items);
  // 항목으로 받은 것이 0건이고 묶음 설치만 있으면 건수·크기 대신 묶음 안내를 보여 준다.
  const bundledOnly = !chips.length && (itemState.bundle || 0) > 0;
  const chipsHtml = !chips.length
    ? (bundledOnly
      ? `<p class="got-empty">묶음으로 받은 자료가 설치되어 있습니다. 아래 '설치된 출처'에서 볼 수 있습니다.</p>`
      : '<p class="got-empty">아직 받은 자료가 없습니다 — 기본 자료는 앱에 들어 있어 바로 읽을 수 있습니다</p>')
    : `<div class="got-chips">${chips.map((c) => {
        const st = gotStatus(c.ids);
        return `<span class="got-chip" data-gotkey="${esc(c.key)}" data-ids="${esc(c.ids.join(','))}" role="button" tabindex="0" title="누르면 목록에서 그 자리로 이동">
          <span class="got-chip-name">${esc(c.label)}</span>
          <span class="got-chip-meta muted">${fmtB(c.bytes)}</span>
          <span class="it-status ${st === '최신' ? 'st-have' : 'st-new'}">${st}</span>
          <span class="got-chip-x" data-gotdel="${esc(c.key)}" role="button" title="이 항목만 지우기">${ic('x', 12)}</span>
        </span>`;
      }).join('')}</div>`;
  const toggle = [['all', '전체'], ['have', '받은 것'], ['none', '안 받은 것']].map(([k, lab]) =>
    `<button type="button" class="it-fbtn${itemState.filter === k ? ' on' : ''}" data-filter="${k}">${lab}</button>`).join('');
  box.innerHTML = `<div class="got-card">
    <div class="got-head">
      <span class="got-count muted"${bundledOnly ? ' hidden' : ''}>${chips.length}건 · ${fmtB(totalBytes)}</span>
      ${rec.updated ? `<span class="got-updated muted">마지막 갱신 ${esc(fmtWhen(rec.updated))}</span>` : ''}
      <span class="spacer"></span>
      <span class="got-toggle">${toggle}</span>
    </div>
    ${chipsHtml}
  </div>`;
  // 필터 토글(전체/받은 것/안 받은 것)
  box.querySelectorAll('.got-toggle .it-fbtn').forEach((b) => (b.onclick = () => { itemState.filter = b.dataset.filter; itemState.focusKind = null; drawItems(); }));
}
// 받은 뒤 목록·카드 상태만 새로 고친다(출처 미리보기 제목은 그대로 둔다).
async function refreshReceived() {
  const src = await invoke('sources');
  itemState.installed = src.length ? src[0].items || [] : [];
  itemState.bundle = src.reduce((a, s) => a + ((s.installed || []).length), 0);
  itemState.received = { items: itemState.installed, updated: (src.length && src[0].decl && src[0].decl.updated) || '' };
  renderGotCard();
  if (itemState.files && itemState.files.length) drawItems();
}
// 칩을 누르면 그 항목을 선택하고 해당 위치로 펼침·스크롤. ✕는 항목(또는 시리즈) 삭제.
function bindGotCard() {
  const box = $('#gotbox');
  if (!box || box._bound) return;
  box._bound = true;
  box.addEventListener('click', async (ev) => {
    const del = ev.target.closest('.got-chip-x');
    if (del) {
      ev.stopPropagation();
      const chip = del.closest('.got-chip');
      const ids = (chip.dataset.ids || '').split(',').filter(Boolean);
      if (!ids.length) return;
      if (!(await confirm(`'${chip.querySelector('.got-chip-name').textContent}' 받은 자료를 지웁니다. 계속할까요?`))) return;
      await run(async () => {
        await invoke('remove_items', { ids });
        msg('지웠습니다.');
        await boot(); await loadSources(); await refreshReceived();
      });
      return;
    }
    const chip = ev.target.closest('.got-chip');
    if (!chip) return;
    const ids = (chip.dataset.ids || '').split(',').filter(Boolean);
    if (!ids.length) return;
    revealItem(ids);
  });
}
// 받은 자료 칩에서 항목(또는 시리즈) 선택·펼침·스크롤. 검색·필터를 풀고 그 자리를 보여 준다.
function revealItem(ids) {
  itemState.q = '';
  itemState.filter = 'all';
  itemState.expanded = itemState.expanded || {};
  const first = itemState.files.find((f) => ids.includes(f.id));
  const isSeries = first && isSplit(first);
  const gkey = groupKeyOf(first || { kind: 'bible' });
  itemState.expanded[groupExpandKey(gkey)] = true;
  // 칩이 가리키는 받은 항목(시리즈면 그 책들)만 선택한다.
  for (const id of ids) if (itemState.files.some((f) => f.id === id)) itemState.sel.add(id);
  drawItems();
  // 스크롤할 대상 타일 data-id(시리즈면 series:<sid>)
  const anchorId = isSeries ? 'series:' + first.series : ids[0];
  const sc = $('#itemsbox .it-scroll');
  const el = sc && sc.querySelector(`[data-id="${CSS.escape(anchorId)}"]`);
  if (el && el.scrollIntoView) { el.scrollIntoView({ behavior: 'smooth', block: 'center' }); }
}
function drawItems() {
  const { files, sel } = itemState;
  const base = files.filter((f) => {
    const st = statusOf(f);
    if (itemState.filter === 'have' && st !== '받음') return false;
    if (itemState.filter === 'none' && st !== '안 받음') return false;
    if (itemState.filter === 'new' && st !== '새 판 있음') return false;
    return true;
  });
  const ql = itemState.q.trim().toLowerCase();
  const qMatch = (f) => !ql || (f.name + ' ' + f.grp + ' ' + (KIND[f.kind] || '') + ' ' + (f.license || '')).toLowerCase().includes(ql);
  const chosen = files.filter((f) => sel.has(f.id));
  const total = chosen.reduce((a, f) => a + f.bytes, 0);

  let filterBar = '<div class="it-bar">';
  for (const [k, lab] of [['all', '전체'], ['have', '받은 것'], ['none', '안 받은 것'], ['new', '새 판 있음']])
    filterBar += `<button type="button" class="it-fbtn${itemState.filter === k ? ' on' : ''}" data-filter="${k}">${lab}</button>`;
  filterBar += `<input id="itq" placeholder="이름·분류·근거로 검색" value="${esc(itemState.q)}"><span class="muted">${chosen.length}/${files.length}항목 선택</span></div>`;

  // 3묶음(역본/원어/주석)을 만들고, 검색 중에는 맞는 항목이 있는 구역만 남기고 전부 펼친다.
  const groups = GROUPS.map((g) => ({ key: g.key, label: g.label, items: base.filter((f) => groupKeyOf(f) === g.key), subs: [] }))
    .map((g) => { g.subs = groupSubs(g.key, g.items); return g; })
    .filter((g) => g.items.length > 0);
  let body = '';
  for (const g of groups) {
    let subs = g.subs;
    if (ql) subs = subs.map((s) => ({ ...s, items: s.items.filter(qMatch) })).filter((s) => s.items.length);
    if (ql && !subs.length) continue;
    const expanded = ql ? true : !!(itemState.expanded && itemState.expanded[groupExpandKey(g.key)]);
    body += groupHtml({ ...g, subs: ql ? subs : g.subs }, expanded);
  }
  if (!body) body = '<p class="muted it-empty">조건에 맞는 항목이 없습니다.</p>';

  renderGotCard();
  $('#itemsbox').innerHTML = `<div class="it-bar">${filterBar}</div><div class="it-scroll">${body}</div>
  <div class="it-foot"><b id="itsum">${chosen.length}개 선택 · 받는 용량 ${fmtB(total)}</b><span class="spacer"></span><button type="button" id="itgo">받기</button><button type="button" id="itdel">고른 것 삭제</button><button type="button" id="ithide">숨기기/보이기</button></div>`;

  itemFrontier = [...$('#itemsbox').querySelectorAll('.it-tile')].map((t) => t.dataset.id);

  const qi = $('#itq'); qi.oninput = () => { itemState.q = qi.value; drawItems(); };
  $('#itemsbox').querySelectorAll('.it-fbtn').forEach((b) => (b.onclick = () => { itemState.filter = b.dataset.filter; itemState.focusKind = null; drawItems(); }));
  // 묶음 체크박스: 그 묶음 전체 선택/해제
  $('#itemsbox').querySelectorAll('.it-cbox').forEach((b) => (b.onclick = () => {
    const gk = b.dataset.gkey;
    const g = groups.find((x) => x.key === gk);
    const ids = (g ? g.items : []).map((f) => f.id);
    const allOn = ids.length > 0 && ids.every((x) => sel.has(x));
    for (const id of ids) allOn ? sel.delete(id) : sel.add(id);
    itemState.focusGroup = gk; itemState.focusKind = g ? g.key : null;
    drawItems();
  }));
  // 묶음 모두 선택/해제 단추
  $('#itemsbox').querySelectorAll('.it-selall').forEach((b) => (b.onclick = () => {
    const gk = b.dataset.gkey;
    const g = groups.find((x) => x.key === gk);
    const ids = (g ? g.items : []).map((f) => f.id);
    const allOn = ids.length > 0 && ids.every((x) => sel.has(x));
    for (const id of ids) allOn ? sel.delete(id) : sel.add(id);
    itemState.focusGroup = gk; itemState.focusKind = g ? g.key : null;
    drawItems();
  }));
  // 묶음 ▸ 펼치기·접기
  $('#itemsbox').querySelectorAll('.it-row-exp').forEach((b) => (b.onclick = () => {
    const gk = b.dataset.gkey;
    itemState.expanded = itemState.expanded || {};
    itemState.expanded[groupExpandKey(gk)] = !itemState.expanded[groupExpandKey(gk)];
    drawItems();
  }));
  // 묶음 머리(체크박스·펼침·타일이 아닌 곳)를 누르면 그 묶음에 초점(⌘A 대상)
  $('#itemsbox').querySelectorAll('.it-group').forEach((r) => r.addEventListener('click', (ev) => {
    if (ev.target.closest('button') || ev.target.closest('.it-tile')) return;
    itemState.focusGroup = r.dataset.gkey; itemState.focusKind = r.dataset.kind;
  }));
  bindTiles();
  bindGotCard();

  if (itemState.local) return drawLocalButtons();
  $('#itgo').onclick = () => run(async () => {
    const ids = files.filter((f) => sel.has(f.id) && statusOf(f) !== '받음').map((f) => f.id);
    if (!ids.length) return msg('받을 항목을 고르세요(이미 받은 항목은 건너뜁니다).', true);
    state.plan = files.filter((f) => ids.includes(f.id)); state.planDone = {};
    $('#progress').hidden = false; msg('받는 중… (중간에 끊겨도 다시 누르면 이어받습니다)');
    await invoke('add_items', { url: itemState.url, ids });
    msg('받기를 마쳤습니다. 검색 색인은 백그라운드에서 만드는 중입니다(성경 보기는 바로 쓸 수 있습니다).');
    state.plan = null; await boot(); await loadSources(); await refreshReceived();
  });
  $('#itdel').onclick = () => run(async () => {
    const ids = files.filter((f) => sel.has(f.id) && statusOf(f) !== '안 받음').map((f) => f.id);
    if (!ids.length) return msg('삭제할 받은 항목을 고르세요.', true);
    if (!(await confirm(`${ids.length}개 항목을 지웁니다. 계속할까요?`))) return;
    await invoke('remove_items', { ids });
    msg('지웠습니다.'); await boot(); await loadSources(); await refreshReceived();
  });
  $('#ithide').onclick = () => {
    const withKey = files.filter((f) => sel.has(f.id) && itemHiddenKey(f));
    const anyHidden = withKey.some((f) => isHidden(itemHiddenKey(f)));
    for (const f of withKey) setHidden(itemHiddenKey(f), !anyHidden);
    drawItems();
  };
}
// 타일 선택(클릭 토글·Shift 범위), 상자 단축키(⌘/Ctrl+A), 영역 드래그 선택 (모두 #itemsbox 위임)
function bindTiles() {
  const box = $('#itemsbox');
  if (!box || box._bound) return;
  box._bound = true;
  box.addEventListener('click', (ev) => {
    const t = ev.target.closest('.it-tile');
    const ex = ev.target.closest('.it-sexp');
    if (ex) { itemState.expanded = itemState.expanded || {}; itemState.expanded[ex.dataset.sid] = !itemState.expanded[ex.dataset.sid]; drawItems(); return; }
    if (t && !ev.target.closest('.it-hide') && !ev.target.closest('.it-grp')) {
      const id = t.dataset.id, sel = itemState.sel;
      if (ev.shiftKey && itemState.anchorId != null && itemState.anchorId !== id) {
        const a = itemFrontier.indexOf(itemState.anchorId), b = itemFrontier.indexOf(id);
        if (a >= 0 && b >= 0) { const lo = Math.min(a, b), hi = Math.max(a, b), on = allSelected(idsOf(itemState.anchorId)); for (let i = lo; i <= hi; i++) for (const x of idsOf(itemFrontier[i])) on ? sel.delete(x) : sel.add(x); }
      } else if (!ev.shiftKey) { const ids = idsOf(id), on = allSelected(ids); for (const x of ids) on ? sel.delete(x) : sel.add(x); }
      itemState.anchorId = id;
      drawItems();
    }
    const h = ev.target.closest('.it-hide');
    if (h) { setHidden(h.dataset.key, h.dataset.on === '1'); drawItems(); }
  });
  document.addEventListener('keydown', (ev) => {
    if ((ev.metaKey || ev.ctrlKey) && (ev.key === 'a' || ev.key === 'A') && itemState.focusKind) {
      const kind = itemState.focusKind;
      ev.preventDefault();
      // focusKind 는 큰 묶음 키(bible/orig/comm)이거나 세부 kind 이다.
      const vis = visibleFiles().filter((f) => groupKeyOf(f) === kind || f.kind === kind);
      if (!vis.length) return;
      const allOn = vis.every((f) => itemState.sel.has(f.id));
      for (const f of vis) allOn ? itemState.sel.delete(f.id) : itemState.sel.add(f.id);
      drawItems();
    }
  });
  // 영역 선택(pointer): 빈 곳에서 드래그 → 직사각형, 걸친 타일 선택(Alt/Option=해제)
  let drag = null;
  box.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    if (ev.target.closest('.it-tile') || ev.target.closest('button') || ev.target.closest('input') || ev.target.closest('select')) return;
    const sc = box.querySelector('.it-scroll');
    const rect = (sc || box).getBoundingClientRect();
    drag = { add: !ev.altKey, moved: false, sx: ev.clientX, sy: ev.clientY, rect, last: new Set() };
    const r = document.createElement('div'); r.className = 'it-rect'; r.id = 'it-rect'; document.body.appendChild(r);
    box.classList.add('dragging');
    ev.preventDefault();
  });
  window.addEventListener('pointermove', (ev) => {
    if (!drag) return;
    if (Math.abs(ev.clientX - drag.sx) > 4 || Math.abs(ev.clientY - drag.sy) > 4) drag.moved = true;
    if (!drag.moved) return;
    const r = $('#it-rect'); if (!r) return;
    // 사각형은 .it-scroll 좌표 기준으로 고정 위치로 그린다.
    r.style.left = Math.min(ev.clientX, drag.sx) + 'px';
    r.style.top = Math.min(ev.clientY, drag.sy) + 'px';
    r.style.width = Math.abs(ev.clientX - drag.sx) + 'px';
    r.style.height = Math.abs(ev.clientY - drag.sy) + 'px';
    const rx1 = Math.min(ev.clientX, drag.sx), ry1 = Math.min(ev.clientY, drag.sy);
    const rx2 = Math.max(ev.clientX, drag.sx), ry2 = Math.max(ev.clientY, drag.sy);
    const hitIds = new Set();
    box.querySelectorAll('.it-tile').forEach((t) => {
      const tr = t.getBoundingClientRect();
      const hit = !(tr.right < rx1 || tr.left > rx2 || tr.bottom < ry1 || tr.top > ry2);
      const ids = idsOf(t.dataset.id);
      hitIds.add(t.dataset.id);
      if (hit) for (const id of ids) drag.add ? itemState.sel.add(id) : itemState.sel.delete(id);
      t.classList.toggle('on', allSelected(ids));
    });
    // 요약줄 즉시 갱신
    const c = itemState.files.filter((f) => itemState.sel.has(f.id));
    const itsum = $('#itsum');
    if (itsum) itsum.textContent = `${c.length}개 선택 · 받는 용량 ${fmtB(c.reduce((a, f) => a + f.bytes, 0))}`;
  });
  window.addEventListener('pointerup', () => {
    if (!drag) return;
    drag = null;
    const r = $('#it-rect'); if (r) r.remove();
    box.classList.remove('dragging');
    drawItems();
  });
}

listen('progress', (ev) => {
  const { label, done, total } = ev.payload;
  $('#progress').hidden = false;
  $('#fill').style.width = (total ? Math.min(100, (done * 100) / total) : 0) + '%';
  const idx = /색인/.test(label);
  $('#ptext').textContent = ` ${label} ${idx ? done.toLocaleString() + ' / ' + total.toLocaleString() + '건' : fmtB(done) + ' / ' + fmtB(total)}`;
  if (state.plan) { state.planDone[label.split(' ')[0]] = Math.max(state.planDone[label.split(' ')[0]] || 0, label.includes('받는 중') ? done : 0); const tot = state.plan.reduce((a, f) => a + f.bytes, 0), got = state.plan.reduce((a, f) => a + Math.min(f.bytes, state.planDone[f.id] || 0), 0); $('#pitems').textContent = `전체 남은 용량 ${fmtB(Math.max(0, tot - got))} (항목 ${state.plan.length}개)`; }
  if (idx) { state.indexing = true; idxNote(label + ' ' + (total ? Math.floor((done * 100) / total) : 0) + '%'); }
});
listen('index-done', (ev) => { state.indexing = false; $('#progress').hidden = true; idxNote(); if (ev.payload) msg('색인 오류: ' + ev.payload, true); else if ($('#srcmsg').textContent.includes('색인')) msg('검색 색인까지 모두 마쳤습니다.'); });
async function idxNote(t) {
  const st = await invoke('index_status').catch(() => null);
  const n = $('#idxnote');
  if (!st || st.ready) { n.hidden = true; return; }
  if (!st.running && !state.indexing) invoke('resume_index');
  n.hidden = false;
  n.textContent = t || '검색 색인을 만드는 중입니다…';
}

// ============================================================ 성경 보기 (패널 시스템)
const VNAME = () => Object.fromEntries(state.versions.map((v) => [v.id, v.name]));

async function boot() {
  const list = await invoke('sources');
  const inst = list.length ? list[0].installed : [];
  const has = inst.some((i) => i.startsWith('bible') || i.startsWith('orig'));
  if (!has) { state.versions = []; $('#vers').innerHTML = ''; $('#panes').innerHTML = '<p class="muted" style="padding:12px 16px">성경 자료가 없습니다. 「설정 > 자료」에서 기본 자료를 받으세요.</p>'; showView('sources'); return; }
  await syncHidden();
  state.books = await invoke('books');
  state.versions = (await invoke('versions')).filter((v) => v.kind !== 'parse' && !isHidden('v:' + v.id));
  restoreView();
  state.vers = state.vers.filter((id) => state.versions.some((v) => v.id === id));
  if (!state.vers.length) { const t = state.versions.filter((v) => v.kind === 'text'); const k = t.find((v) => v.id === '개역개정') || t[0] || state.versions[0]; state.vers = k ? [k.id] : []; }
  $('#book').innerHTML = state.books.map((b) => `<option value="${b.n}">${esc(b.name)}</option>`).join('');
  let g = null, hv = '';
  for (const v of state.versions) { const gg = (v.kind === 'code' ? '원어 번호 본문' : v.file + ' · ' + (v.grp || '')); if (gg !== g) { g = gg; hv += `<div class="g">${esc(g)}</div>`; } hv += `<label title="${esc(v.desc)}"><input type="checkbox" value="${esc(v.id)}" ${state.vers.includes(v.id) ? 'checked' : ''}>${esc(v.name)}</label>`; }
  $('#vers').innerHTML = hv;
  $('#vers-sum').textContent = `번역본 (${state.versions.length}종 중 ${state.vers.length}개)`;
  $('#vers').onchange = () => { state.vers = [...document.querySelectorAll('#vers input:checked')].map((i) => i.value); $('#vers-sum').textContent = `번역본 (${state.versions.length}종 중 ${state.vers.length}개)`; syncBodyPanels(); saveView(); };
  fillChap();
  const backV = state.curVerse;
  await openChapter(null);
  if (backV != null && backV !== false) selectVerse(backV);
  if (state.view && state.view !== 'bible') showView(state.view);
}

function fillChap() {
  const b = state.books.find((x) => x.n === state.bk);
  $('#chap').innerHTML = Array.from({ length: b ? b.ch : 1 }, (_, i) => `<option value="${i + 1}">${i + 1}장</option>`).join('');
  $('#book').value = state.bk; $('#chap').value = state.ch;
}

// 본문 패널들이 고른 번역본을 전역 선택에 맞춘다(기본). 패널 자체 vers 는 유지 허용.
function syncBodyPanels() {
  for (const p of Layout.panels()) if (p.kind === 'body') { p.settings.vers = [...state.vers]; }
  Layout.refreshPanes();
}

// 현재 연동 구절(전역) 읽기
function currentRef() { return { bk: state.bk, ch: state.ch, v: state.curVerse }; }

// 패널이 "지금 보여야 할" 구절
function panelRef(panel) {
  if (panel.linked) return currentRef();
  if (panel.ref) return panel.ref;
  return currentRef();
}

// ---- 자료 로드(전역 캐시, key 로 나눔)
async function loadRows(vers) {
  if (!vers.length) return [];
  return invoke('chapter', { bk: state.bk, ch: state.ch, vers });
}
async function loadNotes(bk, ch, v) {
  return invoke('notes', { bk, ch, v }).catch(() => []);
}
// 장 전체 주석(코어는 v 가 없으면 그 장 전체를 절 순서대로 돌려준다)
async function loadNotesChapter(bk, ch) {
  return invoke('notes', { bk, ch }).catch(() => []);
}
async function loadParse(bk, ch, v) {
  return invoke('parse', { bk, ch, v }).catch(() => []);
}

const cache = {};
function cacheKey(...a) { return JSON.stringify(a); }
async function cached(fn, ...args) {
  const k = cacheKey(...args);
  if (k in cache) return cache[k];
  const r = await fn(...args);
  cache[k] = r;
  return r;
}
function invalidateCache() { for (const k in cache) delete cache[k]; }

// ---- 책갈피·메모·하이라이트(코어 user_* 명령) ----
const HL_COLORS = { yellow: '노랑', green: '초록', pink: '분홍' };
const userCache = {}; // "bk:ch" -> {bookmarks,memos,highlights}
async function getUserData(bk, ch) {
  const k = bk + ':' + ch;
  if (!(k in userCache)) {
    const d = await invoke('user_list', { bk, ch }).catch(() => ({ bookmarks: [], memos: [], highlights: [] }));
    // 코어 user_list 는 책갈피를 전부 돌려주므로, 이 장 범위(절 표시용)로 걸러 캐시한다.
    userCache[k] = { bookmarks: (d.bookmarks || []).filter((b) => b.bk === bk && b.ch === ch), memos: d.memos || [], highlights: d.highlights || [] };
  }
  return userCache[k];
}
function getUserDataSync(bk, ch) {
  const k = bk + ':' + ch;
  return userCache[k] || { bookmarks: [], memos: [], highlights: [] };
}
function invalidateUserData(bk, ch) { delete userCache[bk + ':' + ch]; }
// 절 번호별로 정리한 지도(빠른 표시용).
function userMap(d) {
  const hl = {}, bm = {}, mm = {};
  for (const h of (d.highlights || [])) hl[h.v] = h.color;
  for (const b of (d.bookmarks || [])) (bm[b.v] = bm[b.v] || []).push(b);
  for (const m of (d.memos || [])) (mm[m.v] = mm[m.v] || []).push(m);
  return { hl, bm, mm };
}
// 절 번호 옆에 붙는 작은 표식(책갈피·메모).
function userMarksHtml(um, v) {
  let h = '';
  if (um.bm[v]) h += `<span class="umark bm" data-v="${v}" title="책갈피">${ic('bookmark', 12)}</span>`;
  if (um.mm[v]) h += `<span class="umark mm" data-v="${v}" title="메모">${ic('pencil', 12)}</span>`;
  return h;
}

// ---- 패널 본문 렌더
function renderBody(panel) {
  const ref = panelRef(panel);
  const vers = panel.settings.vers && panel.settings.vers.length ? panel.settings.vers : [...state.vers];
  const side = panel.settings.versLayout === 'side' && vers.length > 1;
  const el = panel.body;
  el.innerHTML = '<p class="muted">불러오는 중…</p>';
  cached(loadRows, vers).then((rows) => getUserData(ref.bk, ref.ch).then((ud) => ({ rows, ud }))).then(({ rows, ud }) => {
    if (panel !== panelByIdLive(panel.id)) return;
    const um = userMap(ud);
    // 패널별 글자 크기 배율/글 폭(전역 따르기 끄면) 적용
    const useGlobal = panel.settings.useGlobal !== false;
    let inline = '';
    if (!useGlobal && panel.settings.fontScale) inline += `font-size:calc(var(--body-size) * ${panel.settings.fontScale});`;
    if (!useGlobal && panel.settings.maxW) inline += `max-width:${panel.settings.maxW};`;
    el.style.cssText = inline;
    const ownSel = panel.linked ? state.sel : new Set(panel.ref && panel.ref.v != null ? [panel.ref.v] : []);
    // 번역본 표시 방식 토글 줄(여러 번역본일 때만)
    const toggle = vers.length > 1
      ? `<div class="vers-layout"><button type="button" class="${side ? '' : 'on'}" data-vl="stack">위아래</button><button type="button" class="${side ? 'on' : ''}" data-vl="side">나란히</button></div>`
      : '';
    const content = rows.map((r) => {
      const sel = ownSel.has(+r.v);
      const hl = um.hl[r.v] ? ` hl-${esc(um.hl[r.v])}` : '';
      return `<div class="vrow ${sel ? 'sel' : ''}${side ? ' side' : ''}${hl}" data-v="${r.v}" data-bk="${ref.bk}" data-ch="${ref.ch}"${side ? ` style="--side-cols:${vers.length}"` : ''}>` +
        `<span class="n vnum ${Fmt.value().target.body.vn}">${r.v}${userMarksHtml(um, r.v)}</span>` +
        `<div class="t">${r.texts.map((t) => `<span class="tline">${vers.length > 1 ? `<span class="vn">${esc(VNAME()[t.ver] || t.ver)}</span>` : ''}${t.html}</span>`).join('')}</div></div>`;
    }).join('') || '<p class="muted">이 장의 본문이 없습니다.</p>';
    el.innerHTML = toggle + content;
    if (window.Layout) Layout.refreshPanelMeta(panel.id);
    bindVerseMenu(el, panel, ref);
    bindMemoMarkers(el, ref);
    const vl = el.querySelector('.vers-layout');
    if (vl) vl.onclick = (ev) => {
      const b = ev.target.closest('button[data-vl]');
      if (!b) return;
      panel.settings.versLayout = b.dataset.vl;
      panel.saveSettings();
      renderBody(panel);
    };
  }).catch((x) => { el.innerHTML = `<p class="err">${esc(x)}</p>`; });
}
function panelByIdLive(id) { return Layout.panelById(id); }

// ---- 절 오른쪽 클릭(맥 Ctrl+클릭)·길게 누르기 메뉴 + 메모 말풍선 · 대화 상자 ----
let ctxMenu = null;
function ctxMenuEl() {
  if (ctxMenu) return ctxMenu;
  ctxMenu = document.createElement('div');
  ctxMenu.id = 'verse-menu';
  ctxMenu.className = 'verse-menu';
  ctxMenu.hidden = true;
  document.body.appendChild(ctxMenu);
  document.addEventListener('pointerdown', (ev) => { if (ctxMenu && !ctxMenu.hidden && !ctxMenu.contains(ev.target)) hideVerseMenu(); });
  return ctxMenu;
}
function hideVerseMenu() { const m = ctxMenuEl(); m.hidden = true; m.textContent = ''; }

// 절 메뉴를 연다(해당 절의 책갈피·메모·하이라이트 상태를 읽어 항목을 정한다).
function showVerseMenu(panel, bk, ch, v, x, y) {
  const m = ctxMenuEl();
  const ud = getUserDataSync(bk, ch);
  const um = userMap(ud);
  const bm = um.bm[v] && um.bm[v][0];
  const mm = um.mm[v] && um.mm[v][0];
  const hl = um.hl[v] || '';
  const ref = `${bookName(bk)} ${ch}:${v}`;
  const item = (label, fn, extra) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = label; if (extra) b.className = extra; b.onclick = () => { hideVerseMenu(); fn(); }; return b; };
  const color = (name, cls) => item(HL_COLORS[name], () => setHighlight(bk, ch, v, name), hl === name ? 'on' : '');
  m.textContent = '';
  const head = document.createElement('div'); head.className = 'vm-head'; head.textContent = ref; m.appendChild(head);
  m.appendChild(item(bm ? '책갈피 빼기' : '책갈피 넣기', () => (bm ? removeBookmark(bm.id, bk, ch) : addBookmark(bk, ch, v))));
  m.appendChild(item('메모 쓰기', () => openMemoDialog(bk, ch, v, mm)));
  const sep = document.createElement('div'); sep.className = 'vm-sep'; m.appendChild(sep);
  m.appendChild(color('yellow', 'cm-yellow'));
  m.appendChild(color('green', 'cm-green'));
  m.appendChild(color('pink', 'cm-pink'));
  m.appendChild(item('하이라이트 지우기', () => setHighlight(bk, ch, v, '')));
  m.hidden = false;
  // 화면 안쪽으로 맞춘다.
  const r = m.getBoundingClientRect();
  const cx = Math.min(x, window.innerWidth - r.width - 8);
  const cy = Math.min(y, window.innerHeight - r.height - 8);
  m.style.left = Math.max(4, cx) + 'px';
  m.style.top = Math.max(4, cy) + 'px';
}

// 본문 패널 안의 절에 오른쪽 클릭/길게 누르기 메뉴를 건다.
function bindVerseMenu(el, panel, ref) {
  const open = (v, x, y) => { const bk = ref.bk, ch = ref.ch; showVerseMenu(panel, bk, ch, v, x, y); };
  el.addEventListener('contextmenu', (ev) => {
    const row = ev.target.closest('.vrow');
    if (!row) return;
    ev.preventDefault();
    open(+row.dataset.v, ev.clientX, ev.clientY);
    return false;
  });
  // 길게 누르기(터치): 550ms 이상 누르고 있으면 메뉴
  let lp = null;
  el.addEventListener('pointerdown', (ev) => {
    const row = ev.target.closest('.vrow');
    if (!row) return;
    lp = { v: +row.dataset.v, x: ev.clientX, y: ev.clientY, t: setTimeout(() => { open(lp.v, lp.x, lp.y); lp = null; }, 550) };
  });
  const cancelLp = () => { if (lp) { clearTimeout(lp.t); lp = null; } };
  el.addEventListener('pointermove', cancelLp);
  el.addEventListener('pointerup', cancelLp);
  el.addEventListener('pointercancel', cancelLp);
}

// 메모 표식을 누르면 말풍선으로 내용을 보여 준다.
function bindMemoMarkers(el, ref) {
  el.addEventListener('click', (ev) => {
    const mk = ev.target.closest('.umark.mm');
    if (!mk) return;
    ev.stopPropagation();
    const v = +mk.dataset.v;
    const ud = getUserDataSync(ref.bk, ref.ch);
    const um = userMap(ud);
    const memos = um.mm[v] || [];
    if (!memos.length) return;
    showMemoBubble(mk, memos);
  });
}
function showMemoBubble(anchor, memos) {
  hideMemoBubble();
  const b = document.createElement('div');
  b.className = 'memo-bubble';
  b.textContent = memos.map((m) => m.body).join('\n');
  document.body.appendChild(b);
  const r = anchor.getBoundingClientRect();
  b.style.left = Math.max(4, r.left) + 'px';
  b.style.top = Math.max(4, r.bottom + 4) + 'px';
  const done = () => hideMemoBubble();
  b.addEventListener('pointerdown', (ev) => ev.stopPropagation());
  setTimeout(() => document.addEventListener('pointerdown', done, { once: true }), 0);
  window.__memoBubble = b;
}
function hideMemoBubble() { const b = window.__memoBubble; if (b) b.remove(); window.__memoBubble = null; }

// 메모 편집 대화 상자(저장·지우기·취소, Esc 로 닫기).
let memoDialog = null;
function memoDialogEl() {
  if (memoDialog) return memoDialog;
  memoDialog = document.createElement('div');
  memoDialog.className = 'memo-dialog-backdrop';
  memoDialog.hidden = true;
  memoDialog.innerHTML = `<div class="memo-dialog"><div class="md-head"><b>메모</b><span class="md-ref muted"></span></div><textarea class="md-body"></textarea><div class="md-actions"><button class="md-del">지우기</button><span class="spacer"></span><button class="md-cancel">취소</button><button class="md-save">저장</button></div></div>`;
  document.body.appendChild(memoDialog);
  memoDialog.addEventListener('pointerdown', (ev) => { if (ev.target === memoDialog) closeMemoDialog(); });
  return memoDialog;
}
function closeMemoDialog() { memoDialogEl().hidden = true; }
function openMemoDialog(bk, ch, v, memo) {
  const d = memoDialogEl();
  d.querySelector('.md-ref').textContent = `${bookName(bk)} ${ch}:${v}`;
  d.querySelector('.md-body').value = memo ? memo.body : '';
  d.dataset.bk = bk; d.dataset.ch = ch; d.dataset.v = v;
  d.dataset.id = memo ? memo.id : '';
  d.hidden = false;
  const ta = d.querySelector('.md-body'); ta.focus();
  const del = d.querySelector('.md-del');
  del.style.display = memo ? '' : 'none';
  d.querySelector('.md-cancel').onclick = closeMemoDialog;
  d.querySelector('.md-save').onclick = () => saveMemoFromDialog();
  del.onclick = () => deleteMemoFromDialog();
}
function saveMemoFromDialog() {
  const d = memoDialogEl();
  const bk = +d.dataset.bk, ch = +d.dataset.ch, v = +d.dataset.v;
  const body = d.querySelector('.md-body').value;
  const id = d.dataset.id ? +d.dataset.id : null;
  closeMemoDialog();
  invoke('memo_save', { id, bk, ch, v, body }).then(() => { invalidateUserData(bk, ch); reRenderUserPanels(bk, ch); }).catch((x) => console.error(x));
}
function deleteMemoFromDialog() {
  const d = memoDialogEl();
  const bk = +d.dataset.bk, ch = +d.dataset.ch, v = +d.dataset.v;
  const id = +d.dataset.id;
  closeMemoDialog();
  invoke('memo_delete', { id }).then(() => { invalidateUserData(bk, ch); reRenderUserPanels(bk, ch); }).catch((x) => console.error(x));
}

// ---- 기록 변경을 코어에 보내고 화면을 다시 그리는 공통 묶음 ----
async function setHighlight(bk, ch, v, color) {
  await invoke('highlight_set', { bk, ch, v, color }).catch((x) => console.error(x));
  invalidateUserData(bk, ch);
  reRenderUserPanels(bk, ch);
}
async function addBookmark(bk, ch, v) {
  await invoke('bookmark_add', { bk, ch, v, label: '' }).catch((x) => console.error(x));
  invalidateUserData(bk, ch);
  reRenderUserPanels(bk, ch);
}
async function removeBookmark(id, bk, ch) {
  await invoke('bookmark_delete', { id }).catch((x) => console.error(x));
  invalidateUserData(bk, ch);
  reRenderUserPanels(bk, ch);
}
// 그 장을 보는 본문 패널과 '내 기록' 패널을 다시 그린다.
function reRenderUserPanels(bk, ch) {
  for (const p of Layout.panels()) {
    if (p.kind === 'body') {
      const r = panelRef(p);
      if (r.bk === bk && r.ch === ch) renderBody(p);
      else renderPanel(p);
    } else if (p.kind === 'records') renderRecords(p);
  }
}

// 주석 한 항목을 화면 조각으로(절 범위 배지를 머리에 붙이고, 선택 절 항목은 왼쪽 색 띠).
// AI 보정본을 보여 주는 풀이에 다는 표시(누르면 원문과 견주어 본다).
function fixTag(n) {
  return n.fixed ? `<button class="fixtag" data-fixs="${esc(n.comm)}" data-fixb="${n.bk}" data-fixq="${n.seq}" title="AI가 보정한 글입니다. 눌러서 원문과 견주어 보거나 되돌립니다.">AI 보정</button>` : '';
}
function noteHtml(n, current) {
  const band = current ? ' current' : '';
  return `<div class="note${band}" data-sk="${Number.isFinite(n.start_key) ? n.start_key : ''}" data-cn="${esc(n.comm_name)}" data-bk="${n.bk}"><h4><span class="cr">${esc(noteRange(n))}</span>${n.kind ? `<span class="tag">${esc(n.kind)}</span>` : ''}${esc(n.title)} <span class="muted">${esc(n.ref)}</span>${fixTag(n)}</h4><div>${n.html}</div></div>`;
}

// 주석 목록을 대표 1개 / 다른 해설 / 장 단위 개요 3층으로 가른다.
// start_key·end_key = 장*1000+절. 대표는 그 절에서 시작하는 가장 넓은 범위.
function commLayers(notes, ref, chapview) {
  const ch = ref.ch;
  const v = ref.v;
  const key = v ? ch * 1000 + v : null;
  const items = notes.map((n) => {
    const sk = Number.isFinite(n.start_key) ? n.start_key : (n.ch1 || ch) * 1000;
    const ek = Number.isFinite(n.end_key) ? n.end_key : sk;
    const ch1 = Number.isFinite(n.ch1) ? n.ch1 : ch;
    const ch2 = Number.isFinite(n.ch2) ? n.ch2 : ch;
    const r = String(n.ref || '').trim();
    // 여러 장에 걸친 장 단위 단락, 또는 '24장' 같은 장 표기, 서론(키 0)
    const multiChapWhole = ch1 !== ch2 && sk % 1000 === 0 && (ek % 1000 === 0 || ek % 1000 === 999);
    const overview = /^\d+장$/.test(r) || multiChapWhole || (sk === 0 && ek === 0);
    return { n, sk, ek, overview };
  });
  const narrow = (a, b) => (a.ek - a.sk) - (b.ek - b.sk);
  let rep = null;
  if (chapview) {
    const lo = ch * 1000, hi = ch * 1000 + 999;
    const inside = items.filter((x) => x.sk <= lo && x.ek >= hi);
    rep = inside.filter((x) => x.overview).sort(narrow)[0] || inside.sort((a, b) => narrow(b, a))[0] || null;
  } else if (key === null) {
    rep = items.filter((x) => x.overview).sort((a, b) => narrow(b, a))[0] || items[0] || null;
  } else {
    const cover = items.filter((x) => x.sk <= key && x.ek >= key);
    const cand = cover.filter((x) => !x.overview);
    const same = cand.filter((x) => x.sk === key);
    if (same.length) rep = same.sort((a, b) => narrow(b, a))[0];
    else if (cand.length) rep = cand.sort((a, b) => b.sk - a.sk)[0];
    if (!rep) rep = cover.sort(narrow)[0] || null; // 대표가 없으면 가장 좁은 포함 항목
  }
  const rest = items.filter((x) => x !== rep);
  return { rep: rep ? rep.n : null, others: rest.filter((x) => !x.overview).map((x) => x.n), overviews: rest.filter((x) => x.overview).map((x) => x.n) };
}

// 주석 항목의 절 범위 표시("24:10", "24:11-13", "24장 전체"). start_key = 장*1000+절.
function noteRange(n) {
  const sk = Number.isFinite(n.start_key) ? n.start_key : null;
  if (sk == null) return String(n.ref || '');
  const ek = Number.isFinite(n.end_key) ? n.end_key : sk;
  const c1 = Math.floor(sk / 1000), v1 = sk % 1000;
  const c2 = Math.floor(ek / 1000), v2 = ek % 1000;
  // 장이 0 인 풀이(책 서론·개관)는 '0장' 대신 '개관'으로 쓴다(절 범위가 있으면 그대로).
  if (!c1 && !c2 && !v1 && !v2) return '개관';
  if (sk === ek) return v1 ? `${c1}:${v1}` : `${c1}장`;
  if (!v1 && v2 === 999) return `${c1}장 전체`;
  const head = v1 ? `${c1}:${v1}` : `${c1}장`;
  if (c1 !== c2) return `${head}-${v2 ? `${c2}:${v2}` : `${c2}장`}`;
  return `${head}-${v2 === 999 ? '끝' : v2}`;
}

// 절 순서(시작 절 → 끝 절 → 원래 차례)로 정렬한다.
function inVerseOrder(list) {
  return list
    .map((n, i) => ({ n, i, sk: Number.isFinite(n.start_key) ? n.start_key : Infinity, ek: Number.isFinite(n.end_key) ? n.end_key : Infinity }))
    .sort((a, b) => a.sk - b.sk || a.ek - b.ek || a.i - b.i)
    .map((x) => x.n);
}

// 장 전체 보기 한 항목: 머리에 절 범위, 단일절 해설은 그 절의 앵커를 단다.
function commItemHtml(n) {
  const sk = Number.isFinite(n.start_key) ? n.start_key : null;
  const ek = Number.isFinite(n.end_key) ? n.end_key : sk;
  const single = sk != null && ek === sk && sk % 1000 > 0;
  const anchor = single ? ` data-anchor="${sk % 1000}" id="comm-v-${sk % 1000}"` : '';
  return `<div class="note cnote" data-sk="${sk == null ? '' : sk}" data-ek="${ek == null ? '' : ek}" data-cn="${esc(n.comm_name)}" data-bk="${n.bk}"${anchor}>` +
    `<h4><span class="cr">${esc(noteRange(n))}</span>${n.kind ? `<span class="tag">${esc(n.kind)}</span>` : ''}${esc(n.title)}${fixTag(n)}</h4><div>${n.html}</div></div>`;
}

// 선택한 절의 해설 위치로 스크롤하고 잠깐 강조한다(패널 다시 그리지 않음).
function commScroll(panel, ref) {
  const box = panel.body;
  const list = box.querySelector('.comm-list');
  if (!list) return;
  if (ref.v == null) { box.scrollTop = 0; return; }
  const key = ref.ch * 1000 + ref.v;
  const items = [...list.querySelectorAll('.cnote')];
  const sk = (x) => Number(x.dataset.sk), ek = (x) => Number(x.dataset.ek);
  // 정확히 그 절에서 시작하는 항목 → 그 절을 포함하는 항목(가장 가까이 시작한 것) 순서로 찾는다.
  const exact = items.find((x) => sk(x) === key);
  const cover = items.filter((x) => sk(x) <= key && ek(x) >= key).sort((a, b) => sk(b) - sk(a) || ek(a) - ek(b));
  const target = exact || cover[0];
  if (!target) return;
  target.scrollIntoView({ block: 'start' });
  list.querySelectorAll('.cnote.hl').forEach((x) => x.classList.remove('hl')); // 앞서 켜 둔 강조는 끈다
  target.classList.add('hl');
  clearTimeout(panel._hlT);
  panel._hlT = setTimeout(() => target.classList.remove('hl'), 1600);
}

// 지금 화면에 그려 둔 내용이 그대로 쓸 수 있는지 판단하는 빠른 키(구절만 바뀌면 스크롤만 한다).
function commQuickKey(panel, ref) {
  const whole = panel.settings.chapview !== false;
  return [ref.bk, ref.ch, whole ? 'chap' : 'v' + (ref.v == null ? '' : ref.v), panel.settings.multi === true ? 'multi' : 'one', panel.settings.series || ''].join('|');
}

function renderComm(panel) {
  const ref = panelRef(panel);
  const el = panel.body;
  const whole = panel.settings.chapview !== false; // 장 전체 모드가 기본
  // 이미 같은 장·같은 시리즈로 그려 두었으면 다시 그리지 않고 그 절로만 스크롤한다.
  const qk = commQuickKey(panel, ref);
  if (panel._commQk === qk && el.querySelector('.comm-wrap')) { if (whole) commScroll(panel, ref); return; }
  el.innerHTML = '<p class="muted">불러오는 중…</p>';
  Promise.all([whole ? cached(loadNotesChapter, ref.bk, ref.ch) : cached(loadNotes, ref.bk, ref.ch, ref.v), invoke('comm_series').catch(() => [])]).then(([notes, splitInfo]) => {
    if (panel !== panelByIdLive(panel.id)) return;
    if (commQuickKey(panel, panelRef(panel)) !== qk) return; // 그 사이 설정이 바뀌었으면 버린다
    // 이름 → 주석 코드 매핑 후, 숨긴 시리즈(코드 기준)를 걸러낸다.
    const commCode = new Map();
    for (const n of notes) if (!commCode.has(n.comm_name)) commCode.set(n.comm_name, n.comm);
    // 책별로 나눠 받는 시리즈: 이 책을 아직 안 받았어도 탭은 두고 안내 문구를 보여 준다.
    const missing = new Map();
    for (const s of splitInfo || []) if (s.books.includes(ref.bk) && !s.have.includes(ref.bk)) { missing.set(s.name, s); if (!commCode.has(s.name)) commCode.set(s.name, s.id); }
    const missMsg = (name) => { const last = [...name].pop().charCodeAt(0); const josa = last >= 0xAC00 && last <= 0xD7A3 && (last - 0xAC00) % 28 ? '은' : '는'; return `<p class="muted comm-miss">이 책의 ${esc(name)}${josa} 받지 않았습니다(자료 출처에서 받기).</p>`; };
    const comms = [...commCode.keys()].filter((name) => !isHidden('s:' + commCode.get(name)));
    let cur = panel.settings.series;
    if (!comms.includes(cur)) cur = comms[0] || null;
    panel.settings.series = cur; panel.saveSettings();
    const multi = panel.settings.multi === true && comms.length > 1;
    const seriesRows = (multi ? comms : [cur]).filter(Boolean);
    const tabs = comms.map((c) => `<button class="${!multi && c === cur ? 'on' : ''}" data-c="${esc(c)}">${esc(c)}</button>`).join('') +
      (whole && comms.length > 1 ? `<button class="${multi ? 'on' : ''}" data-multi="1" title="모든 주석을 절 순서대로 이어서 보기">이어 보기</button>` : '');
    const cvBtn = (m, label) => `<button data-cv="${m}" class="${(whole ? m === 'chap' : m === 'verse') ? 'on' : ''}">${label}</button>`;
    // 글로 된 주석(차례가 있는 풀이)만 AI 보정을 할 수 있다. 매튜헨리처럼 html 로 받은 것은 뺀다.
    const fixable = comms.filter((name) => notes.some((n) => n.comm_name === name && n.seq >= 0)).map((name) => ({ id: commCode.get(name), name }));
    const fixBtn = fixable.length ? `<button class="fixbtn" data-fix="1" title="AI로 주석 글의 줄바꿈·띄어쓰기·글자 오류 바로잡기">${ic('sparkles', 13)}보정</button>` : '';
    const top = comms.length
      ? `<div class="comm-top"><div class="subtabs">${tabs}</div><div class="comm-tools">${fixBtn}<div class="cv">${cvBtn('verse', '절')}${cvBtn('chap', '장 전체')}</div></div></div>`
      : '';
    let body = '';
    if (whole) {
      // 장 전체를 절 순서대로 그대로 다 보여준다(접지 않는다). 여러 시리즈면 시리즈마다 이어서.
      body = seriesRows.map((name) => {
        const items = inVerseOrder(notes.filter((n) => n.comm_name === name && !isHidden('s:' + n.comm)));
        const head = multi ? `<div class="csec">${esc(name)}</div>` : '';
        return head + (items.length ? items.map(commItemHtml).join('') : missing.has(name) ? missMsg(name) : '<p class="muted">이 장의 주석이 없습니다.</p>');
      }).join('');
    } else {
      const mine = notes.filter((n) => n.comm_name === cur && !isHidden('s:' + n.comm));
      const { rep, others, overviews } = commLayers(mine, ref, ref.v == null);
      body = rep ? noteHtml(rep, true) : '';
      if (others.length) body += `<details class="note-more"><summary><span class="mo">이 절을 포함한 다른 해설 ${others.length}개</span><span class="mo-sub">${esc(inVerseOrder(others).map(noteRange).join(' · '))}</span></summary>${others.map((n) => noteHtml(n)).join('')}</details>`;
      if (overviews.length) body += `<details class="note-more"><summary><span class="mo">여러 장에 걸친 큰 단락 개요 ${overviews.length}개</span><span class="mo-sub">${esc(inVerseOrder(overviews).map(noteRange).join(' · '))}</span></summary>${overviews.map((n) => noteHtml(n)).join('')}</details>`;
      if (!body) body = missing.has(cur) ? missMsg(cur) : '<span class="muted">이 자리의 주석이 없습니다.</span>';
    }
    if (!body) body = '<p class="muted">이 장의 주석이 없습니다.</p>';
    el.innerHTML = `<div class="comm-wrap">${top}<div class="notes${whole ? ' comm-list' : ''}">${body}</div></div>`;
    const top0 = el.querySelector('.comm-top');
    if (top0) top0.onclick = (ev) => {
      const b = ev.target.closest('button');
      if (!b) return;
      if (b.dataset.fix) {
        const mine = fixable.find((s) => s.name === cur) || fixable[0];
        if (window.NoteFix && mine) NoteFix.open(panel, { series: mine.id, seriesList: fixable, bk: ref.bk, ch: ref.ch });
      } else if (b.dataset.cv) {
        const want = b.dataset.cv === 'chap';
        if ((panel.settings.chapview !== false) === want) return;
        panel.settings.chapview = want; panel.saveSettings(); panel._commQk = null;
        renderComm(panel);
      } else if (b.dataset.multi) {
        panel.settings.multi = panel.settings.multi !== true; panel.saveSettings(); panel._commQk = null;
        renderComm(panel);
      } else if (b.dataset.c) {
        panel.settings.series = b.dataset.c; panel.saveSettings(); panel._commQk = null;
        Layout.refreshPanelMeta(panel.id); renderComm(panel);
      }
    };
    el.querySelector('.notes').onclick = (ev) => {
      const f = ev.target.closest('.fixtag');
      if (f) { if (window.NoteFix) NoteFix.compare(panel, { series: f.dataset.fixs, bk: +f.dataset.fixb, seq: +f.dataset.fixq }); return; }
      const a = ev.target.closest('a.sc'); if (a) showLex(a.dataset.c, panel);
    };
    panel._commQk = qk;
    Layout.refreshPanelMeta(panel.id);
    if (whole) requestAnimationFrame(() => commScroll(panel, panelRef(panel)));
  }).catch((x) => { el.innerHTML = `<p class="err">${esc(x)}</p>`; });
}

function renderParse(panel) {
  const ref = panelRef(panel);
  const el = panel.body;
  el.innerHTML = '<p class="muted">불러오는 중…</p>';
  cached(loadParse, ref.bk, ref.ch, ref.v).then((words) => {
    if (panel !== panelByIdLive(panel.id)) return;
    el.innerHTML = words.length ? '<table class="parse"><tr><th>원어</th><th>번호</th><th>원형</th><th>음역</th><th>문법</th><th>뜻</th></tr>' + words.map((w) => `<tr data-c="${esc(w.code)}"><td>${esc(w.w)}</td><td>${esc(w.code)}</td><td>${esc(w.lemma)}</td><td>${esc(w.tr)}</td><td>${esc(w.parse)}</td><td>${esc(w.gloss)}</td></tr>`).join('') + '</table>' : '<span class="muted">원전 분해 자료가 없습니다.</span>';
    el.querySelector('table').onclick = (ev) => { const tr = ev.target.closest('tr[data-c]'); if (tr && tr.dataset.c) showLex(tr.dataset.c, panel); };
  }).catch((x) => { el.innerHTML = `<p class="err">${esc(x)}</p>`; });
}

function renderLex(panel) {
  const el = panel.body;
  if (!panel.settings.code) { el.innerHTML = '<span class="muted">본문·주석·원전 분해에서 번호를 누르면 사전이 나옵니다.</span>'; return; }
  showLex(panel.settings.code, panel);
}

function renderSearch(panel) {
  const el = panel.body;
  const q = panel.settings.q || '';
  el.innerHTML = `<div class="bar" style="border:none;padding:0 0 6px"><input class="p-search-q" placeholder="검색어" value="${esc(q)}" style="flex:1"><button class="p-search-go">검색</button></div><div class="p-search-result"></div>`;
  const inp = el.querySelector('.p-search-q');
  const go = el.querySelector('.p-search-go');
  const result = el.querySelector('.p-search-result');
  const doIt = () => {
    const qq = inp.value.trim();
    panel.settings.q = qq; panel.saveSettings();
    if (!qq) { result.innerHTML = ''; return; }
    result.innerHTML = '<p class="muted">검색 중…</p>';
    cached(doSearchRaw, qq).then((hits) => {
      if (panel !== panelByIdLive(panel.id)) return;
      const vname = VNAME();
      result.innerHTML = (hits.length ? '' : '<p class="muted">결과가 없습니다.</p>') + hits.map((h, i) => `<div class="hit" data-i="${i}"><b>${h.area === 'article' ? '소논문 ' + esc(h.ref_) : esc(bookName(h.bk)) + ' ' + h.ch + (h.v ? ':' + h.v : '')}</b> <span class="tag">${esc(h.area === 'bible' ? vname[h.src] || h.src : h.src)}</span><div>${esc(h.snippet).replace(/\[([^\]]*)\]/g, '<mark>$1</mark>')}</div></div>`).join('');
      result.onclick = (ev) => { const d = ev.target.closest('.hit'); if (!d) return; const h = hits[+d.dataset.i]; if (h.area === 'article') { showView('articles'); openArticle(h.note_id, h.ref_); return; } state.bk = h.bk || state.bk; state.ch = h.ch || 1; fillChap(); openChapter(h.v || null); };
    }).catch((x) => { result.innerHTML = `<p class="err">${esc(x)}</p>`; });
  };
  go.onclick = doIt;
  inp.addEventListener('keydown', (ev) => ev.key === 'Enter' && doIt());
}
async function doSearchRaw(q) {
  return invoke('search_text', { q, area: 'bible', vers: state.vers });
}

// 소논문 본문: 글에 그대로 남은 `## 제목`·`### 제목` 줄을 소제목으로 그리고 머리의 # 을 뗀다.
// 본문 html 은 줄바꿈을 <br> 로 가진 글이라(html::text_to_html) 줄 단위로 나눠 다시 만든다.
function articleBodyHtml(html) {
  const src = String(html || '');
  if (!src) return src;
  const segs = src.split(/<br\s*\/?>/i);
  let out = '';
  let buf = [];
  const flush = () => {
    if (buf.some((x) => x.trim())) out += '<p>' + buf.join('<br>') + '</p>';
    buf = [];
  };
  for (const raw of segs) {
    const line = raw.trim();
    const m = line.match(/^(#{2,3})\s+(.+)$/);
    if (m) {
      flush();
      const tag = m[1].length === 2 ? 'h3' : 'h4';
      out += '<' + tag + ' class="art-h">' + m[2].trim() + '</' + tag + '>';
    } else if (!line) flush();
    else buf.push(raw.replace(/^\s+|\s+$/g, ''));
  }
  flush();
  return out;
}
function renderArticlePanel(panel) {
  const el = panel.body;
  el.innerHTML = '<p class="muted">불러오는 중…</p>';
  invoke('articles').then((list) => {
    if (panel !== panelByIdLive(panel.id)) return;
    el.innerHTML = list.length ? list.map((a) => `<div class="hit" data-id="${a.id}" data-t="${esc(a.title)}"><b>${esc(a.title)}</b> <span class="tag">${esc(a.src_name)}</span> <span class="muted">${esc(a.section)} · ${a.chars.toLocaleString()}자</span></div>`).join('') : '<p class="muted">소논문 자료가 없습니다.</p>';
    el.onclick = (ev) => { const d = ev.target.closest('.hit'); if (d) openArticleBody(d.dataset.id, d.dataset.t, el, panel); };
  }).catch((x) => { el.innerHTML = `<p class="err">${esc(x)}</p>`; });
}
async function openArticleBody(id, title, el, panel) {
  const body = await invoke('article_body', { id }).catch((x) => `<p class="err">${esc(x)}</p>`);
  el.innerHTML = `<button class="btn btn-quiet" id="art-back" title="목록으로">${ic('chevron-left', 14)}목록</button><div id="article-title">${esc(title || '')}</div><div class="art-body fmt-body">${articleBodyHtml(body)}</div>`;
  const back = el.querySelector('#art-back');
  if (back && panel) back.onclick = () => renderArticlePanel(panel);
}

// ---- 내 기록 패널(책갈피·메모 목록, 최근 순, 누르면 연동 본문이 그 절로 이동) ----
async function renderRecords(panel) {
  const el = panel.body;
  const q = (panel.settings.q || '').trim();
  el.innerHTML = `<div class="rec-bar"><input class="rec-q" placeholder="거르기 (절 표기·내용)" value="${esc(q)}"><span class="muted rec-count"></span></div><div class="rec-list"><p class="muted">불러오는 중…</p></div>`;
  const inp = el.querySelector('.rec-q');
  const list = el.querySelector('.rec-list');
  const draw = async () => {
    const d = await invoke('user_list', { bk: state.bk, ch: 0 }).catch(() => ({ bookmarks: [], memos: [], highlights: [] }));
    const ql = (inp.value || '').trim().toLowerCase();
    const rows = [];
    for (const m of d.memos || []) rows.push({ type: 'memo', id: m.id, bk: m.bk, ch: m.ch, v: m.v, t: '메모', body: m.body, ts: m.updated });
    for (const b of d.bookmarks || []) rows.push({ type: 'bookmark', id: b.id, bk: b.bk, ch: b.ch, v: b.v, t: '책갈피', body: b.label, ts: b.created });
    // 최근 순(없는 ts 는 뒤로)
    rows.sort((a, b) => String(b.ts || '').localeCompare(String(a.ts || '')) || b.bk - a.bk || b.ch - a.ch || b.v - a.v);
    const ref = (r) => `${bookName(r.bk)} ${r.ch}:${r.v}`;
    const shown = rows.filter((r) => !ql || (ref(r) + ' ' + (r.body || '') + ' ' + r.t).toLowerCase().includes(ql));
    el.querySelector('.rec-count').textContent = `${shown.length}건`;
    if (!shown.length) { list.innerHTML = '<p class="muted">기록이 없습니다.</p>'; return; }
    list.innerHTML = shown.map((r) => {
      const icon = r.type === 'memo' ? ic('pencil', 14) : ic('bookmark', 14);
      return `<div class="rec-item" data-bk="${r.bk}" data-ch="${r.ch}" data-v="${r.v}">` +
        `<span class="rec-icon">${icon}</span><span class="rec-ref">${esc(ref(r))}</span><span class="rec-body">${esc(r.body || '')}</span></div>`;
    }).join('');
    list.onclick = (ev) => {
      const it = ev.target.closest('.rec-item');
      if (!it) return;
      const bk = +it.dataset.bk, ch = +it.dataset.ch, v = +it.dataset.v;
      state.bk = bk; state.ch = ch; fillChap();
      showView('bible');
      openChapter(v).then(() => {
        // 연동 본문 패널을 그 절로 옮기고 선택 표시도 함께 한다.
        state.curVerse = v; state.sel = new Set([v]); state.last = v;
        for (const p of Layout.panels()) if (p.kind === 'body' && p.linked) { p.ref = null; p.linked = true; renderBody(p); }
        saveView();
      });
    };
  };
  inp.oninput = () => { panel.settings.q = inp.value; panel.saveSettings(); draw(); };
  await draw();
}

function renderPanel(panel) {
  switch (panel.kind) {
    case 'body': renderBody(panel); break;
    case 'comm': renderComm(panel); break;
    case 'parse': renderParse(panel); break;
    case 'lex': renderLex(panel); break;
    case 'search': renderSearch(panel); break;
    case 'article': renderArticlePanel(panel); break;
    case 'records': renderRecords(panel); break;
  }
}

function panelTitle(panel) {
  const s = panel.settings;
  if (panel.kind === 'body') {
    const vers = (s.vers && s.vers.length ? s.vers : state.vers);
    return vers.map((id) => VNAME()[id] || id).join(', ') || '번역본 없음';
  }
  if (panel.kind === 'comm') return s.series || '주석';
  if (panel.kind === 'search') return s.q || '';
  if (panel.kind === 'records') return '책갈피·메모';
  return '';
}

// ---- 사전 팝업(패널 내부)
async function showLex(code, panel) {
  panel.settings.code = code; panel.saveSettings();
  const el = panel.body;
  const es = (await invoke('lex', { code }).catch(() => [])).filter((e) => !isHidden('d:' + e.dict));
  if (panel !== panelByIdLive(panel.id)) return;
  el.innerHTML = es.length ? es.map((e) => `<div class="lex"><b>${esc(e.code)} ${esc(e.head)}</b> <span class="tag">${esc(e.dict === 'HebGrkKo' ? '한글 원어사전' : e.dict === 'HebGrkEn' ? '영어 원어사전' : e.dict)}</span><div>${e.html}</div></div>`).join('') : `<div class="lex muted">${esc(code)}: 사전에 이 낱말이 없습니다.</div>`;
}

// ---- 전역 렌더
function renderAll() {
  for (const p of Layout.panels()) renderPanel(p);
}

// ---- 장 열기(연동 갱신)
async function openChapter(focusV) {
  fillChap();
  if (!state.vers.length) { $('#panes').innerHTML = '<p class="muted" style="padding:12px 16px">번역본을 하나 이상 고르세요.</p>'; return; }
  invalidateCache();
  state.curVerse = (focusV != null && focusV !== false) ? focusV : null;
  state.sel.clear(); state.last = null;
  state.panelData = {};
  renderAll();
  saveView();
}

// ---- 패널 본문에서 절 클릭 시 연동 갱신
function panelFromEvent(ev) {
  const pane = ev.target.closest('.p-pane');
  return pane ? Layout.panelById(pane.dataset.pid) : null;
}

function onBodyClick(ev) {
  const a = ev.target.closest('a.sc');
  if (a) { const p = panelFromEvent(ev); if (p) showLex(a.dataset.c, p); return; }
  const row = ev.target.closest('.vrow');
  if (!row) return;
  const v = +row.dataset.v;
  const panel = panelFromEvent(ev);
  if (!panel) return;
  const bk = +row.dataset.bk || state.bk, ch = +row.dataset.ch || state.ch;
  if (panel.linked) {
    selectVerse(v, ev.shiftKey);
  } else {
    panel.ref = { bk, ch, v };
    renderPanel(panel);
  }
}

function selectVerse(v, extend) {
  if (extend && state.last && state.last >= 0) { state.sel.clear(); for (let i = Math.min(v, state.last); i <= Math.max(v, state.last); i++) state.sel.add(i); }
  else { state.sel = new Set([v]); state.last = v; }
  state.curVerse = v;
  // 연동 패널만 다시 그린다(선택 강조·주석·원전 연동)
  for (const p of Layout.panels()) if (p.linked) renderPanel(p);
  saveView();
}

// ---- 패널 body 클릭 위임(렌더 때마다 교체되므로 위임은 #panes 에 두고 이벤트로 분기)
function attachPanelEvents() {
  document.querySelector('#panes').addEventListener('click', (ev) => {
    const pane = ev.target.closest('.p-pane');
    if (!pane) return;
    const panel = Layout.panelById(pane.dataset.pid);
    if (!panel) return;
    if (panel.kind === 'body') onBodyClick(ev);
  });
}

// ---- 상단 내비게이션
$('#book').onchange = () => { state.bk = +$('#book').value; state.ch = 1; openChapter(false); };
$('#chap').onchange = () => { state.ch = +$('#chap').value; openChapter(false); };
$('#prev').onclick = () => { if (state.ch > 1) { state.ch--; openChapter(false); } };
$('#next').onclick = () => { const b = state.books.find((x) => x.n === state.bk); if (b && state.ch < b.ch) { state.ch++; openChapter(false); } };

// ---- 배치/서식 툴바
let lastName = '';
function toolbarName() {
  const el = $('#layout-name');
  if (!el) return;
  el.textContent = lastName ? '지금 배치: ' + lastName : '저장하지 않은 배치';
}

// 패널 추가 메뉴(기준서 3.2): 종류를 작은 메뉴에서 고른다.
function buildPanelMenu() {
  const menu = $('#panel-menu');
  if (!menu) return;
  const KIND_ICON = { body: 'book-open', comm: 'file-text', parse: 'type', lex: 'book-open', search: 'search', article: 'file-text', records: 'bookmark' };
  menu.innerHTML = '';
  for (const [k, meta] of Object.entries(Layout.PANEL_META)) {
    const b = document.createElement('button');
    b.type = 'button';
    b.dataset.kind = k;
    b.innerHTML = `${ic(KIND_ICON[k] || 'plus', 16)}<span>${esc(meta.name)}</span>`;
    b.onclick = () => {
      Layout.addPanel(k);
      toolbarName();
      const w = $('#panel-wrap');
      if (w) w.open = false;
    };
    menu.appendChild(b);
  }
}

$('#layout-save').onclick = async () => {
  const name = prompt('배치 이름:');
  if (!name) return;
  const root = Layout.currentRoot();
  const existing = Layout.layoutNames().includes(name);
  if (existing && !(await confirm(`"${name}" 배치를 덮어씁니다. 계속할까요?`))) return;
  Layout.saveLayout(name, root, true);
  lastName = name;
  toolbarName();
};

$('#layout-load').onclick = () => {
  const names = Layout.layoutNames();
  if (!names.length) return alert('저장된 배치가 없습니다.');
  const s = prompt('불러올 배치 이름 (기본 포함):\n' + names.map((n, i) => `${i + 1}. ${n}`).join('\n'));
  if (!s) return;
  const n = parseInt(s, 10);
  const name = (n >= 1 && n <= names.length) ? names[n - 1] : s.trim();
  const root = Layout.loadLayout(name, true);
  if (root) { Layout.setRoot(root); lastName = name; toolbarName(); }
};

$('#layout-default').onclick = () => {
  const s = prompt('기본 배치 선택:\n1. 본문만\n2. 본문+주석\n3. 본문·주석·원어');
  if (!s) return;
  const defs = Layout.defaults();
  const key = s.trim() === '1' ? '본문만' : s.trim() === '2' ? '본문+주석' : (s.trim() === '3' ? '본문·주석·원어' : s.trim());
  if (defs[key]) { Layout.setRoot(defs[key].root); lastName = key; toolbarName(); }
};

// 메뉴 항목을 누르면 그 메뉴를 닫고, 바깥을 누르면 열린 메뉴를 모두 닫는다.
document.querySelectorAll('#layout-menu .menu button').forEach((b) => b.addEventListener('click', () => { const d = $('#layout-menu'); if (d) d.open = false; }));
document.addEventListener('pointerdown', (ev) => {
  document.querySelectorAll('.menu-wrap[open]').forEach((d) => { if (!d.contains(ev.target)) d.open = false; });
});

// ---- 서식 UI (오른쪽 서랍)
function buildFormatUI() {
  const host = document.createElement('div');
  host.id = 'format-pop';
  host.className = 'format-pop';
  host.hidden = true;
  const ws = document.body;
  ws.appendChild(host);
  return host;
}

let formatHost = null;
let formatTarget = 'all'; // 'all' | panel id

function fmtOpts(targetId) {
  const f = Fmt.target(targetId);
  const app = Fmt.appFonts ? Fmt.appFonts() : [];
  const avail = (Fmt.availableFonts ? Fmt.availableFonts() : Fmt.FONT_CANDIDATES).filter((x) => x !== '-apple-system');
  // 맨 위는 '시스템 기본'(-apple-system), 그 다음 '앱 글꼴'(항상 보임), 그 다음 '이 컴퓨터 글꼴'(설치된 것만).
  const option = (val, label, cur) => `<option value="${esc(val)}" ${val === cur ? 'selected' : ''}>${esc(label)}</option>`;
  // 현재값이 목록에 없으면(예: 이전 저장 글꼴이 지금 미설치) 그대로 보여 준다.
  const known = ['-apple-system'].concat(app, avail);
  let fonts = f.font && !known.includes(f.font) ? option(f.font, f.font, f.font) : '';
  fonts += option('-apple-system', '시스템 기본', f.font);
  fonts += `<optgroup label="앱 글꼴">` + app.map((x) => option(x, x, f.font)).join('') + `</optgroup>`;
  if (avail.length) fonts += `<optgroup label="이 컴퓨터 글꼴">` + avail.map((x) => option(x, x, f.font)).join('') + `</optgroup>`;
  const vns = Fmt.VN_MODES.map((m) => `<label><input type="radio" name="vn" value="${m.id}" ${f.vn === m.id ? 'checked' : ''}>${m.name}</label>`).join(' ');
  return {
    f, fonts, vns,
  };
}

function openFormat() {
  if (!formatHost) formatHost = buildFormatUI();
  formatHost.hidden = false;
  formatTarget = 'all';
  renderFormatHost();
}

function openPanelFormat(panel) {
  if (!formatHost) formatHost = buildFormatUI();
  formatHost.hidden = false;
  formatTarget = panel; // Panel 객체
  renderFormatHost();
}

function renderFormatHost() { renderFormatInto(formatHost, formatTarget, { head: true }); }

// 서식 그리는 일은 한 곳에 두고, 그리는 자리(host)만 인자로 받는다.
// 설정의 서식 갈래는 window.FormatUI.render(요소) 로 같은 코드를 부른다(head 없이).
function renderFormatInto(host, target, opts) {
  opts = opts || {};
  // 이 자리를 다시 그리는 함수(서랍이면 서랍, 설정 갈래면 설정 갈래)
  const redraw = opts.redraw || renderFormatHost;
  const isPanel = target !== 'all';
  const panel = isPanel ? target : null;
  // 패널 서식: 폰트 크기 배율과 전체 따르기 여부. 전체 서식은 공통.
  host.innerHTML = opts.head === false ? '' : `<div class="fp-head"><b>${isPanel ? (panel.name() + ' 서식') : '글 서식'}</b> <button type="button" class="fp-close" title="닫기" aria-label="닫기">${ic('x', 16)}</button></div>`;
  const body = document.createElement('div');
  body.className = 'fp-body';

  if (isPanel) {
    const useGlobal = panel.settings.useGlobal !== false;
    body.innerHTML = `
      <label><input type="checkbox" id="fp-global" ${useGlobal ? 'checked' : ''}> 전체 서식 따르기</label>
      <div id="fp-panel" ${useGlobal ? 'style="opacity:.5;pointer-events:none"' : ''}>
        <div>글자 크기 배율: <input id="fp-scale" type="number" step="0.1" min="0.5" max="3" value="${panel.settings.fontScale || 1}"></div>
        <div>글 폭: <input id="fp-maxw" value="${esc(panel.settings.maxW || '')}" placeholder="예: 46em (비우면 공통)"></div>
      </div>`;
    // 값이 바뀌면 바로 반영
    const applyPanel = () => {
      panel.settings.useGlobal = body.querySelector('#fp-global').checked;
      panel.settings.fontScale = parseFloat(body.querySelector('#fp-scale').value) || 1;
      panel.settings.maxW = body.querySelector('#fp-maxw').value.trim() || null;
      panel.saveSettings();
      renderAll();
    };
    body.querySelector('#fp-global').onchange = () => {
      const u = body.querySelector('#fp-global').checked;
      body.querySelector('#fp-panel').style.cssText = u ? 'opacity:.5;pointer-events:none' : '';
      applyPanel();
    };
    body.querySelector('#fp-scale').oninput = applyPanel;
    body.querySelector('#fp-maxw').oninput = applyPanel;
  } else {
    const targets = Fmt.TARGETS;
    const tb = document.createElement('div');
    tb.className = 'fp-tabs';
    let activeTarget = 'body';
    const content = document.createElement('div');
    content.className = 'fp-content';
    function showTarget(tid) {
      activeTarget = tid;
      [...tb.children].forEach((b) => b.classList.toggle('on', b.dataset.t === tid));
      const o = fmtOpts(tid);
      content.innerHTML = `
        <div class="fp-row"><label>글꼴</label><select class="fp-font">${o.fonts}</select></div>
        <div class="fp-row"><label>크기</label><input class="fp-size" type="number" min="8" max="72" value="${o.f.size}">px</div>
        <div class="fp-row"><label>줄 간격</label><input class="fp-line" type="number" step="0.1" min="1" max="3" value="${o.f.line}"></div>
        <div class="fp-row"><label>자간</label><input class="fp-letter" value="${esc(o.f.letter)}"></div>
        <div class="fp-row"><label>문단 간격</label><input class="fp-para" value="${esc(o.f.para)}"></div>
        <div class="fp-row"><label>글 폭</label><input class="fp-maxw" value="${esc(o.f.maxW)}" placeholder="46em / none"></div>
        <div class="fp-row"><label>정렬</label><select class="fp-align"><option value="left" ${o.f.align === 'left' ? 'selected' : ''}>왼쪽</option><option value="justify" ${o.f.align === 'justify' ? 'selected' : ''}>양쪽</option></select></div>
        <div class="fp-row"><label>절 번호</label><span class="fp-vn">${o.vns}</span></div>`;
      // 값이 바뀌면 바로 반영
      const applyNow = () => {
        const patch = {
          font: content.querySelector('.fp-font').value,
          size: +content.querySelector('.fp-size').value,
          line: +content.querySelector('.fp-line').value,
          letter: content.querySelector('.fp-letter').value.trim(),
          para: content.querySelector('.fp-para').value.trim(),
          maxW: content.querySelector('.fp-maxw').value.trim(),
          align: content.querySelector('.fp-align').value,
          vn: content.querySelector('.fp-vn input:checked').value,
        };
        Fmt.setTarget(tid, patch);
        renderAll();
      };
      content.querySelector('.fp-font').onchange = () => {
        // 웹글꼴을 미리 불러 둔 뒤 적용한다(안 불렸어도 바로 모양이 바뀌게).
        const v = content.querySelector('.fp-font').value;
        if (Fmt.preloadFont) Fmt.preloadFont(v).then(applyNow);
        applyNow();
      };
      content.querySelector('.fp-size').oninput = applyNow;
      content.querySelector('.fp-line').oninput = applyNow;
      content.querySelector('.fp-letter').oninput = applyNow;
      content.querySelector('.fp-para').oninput = applyNow;
      content.querySelector('.fp-maxw').oninput = applyNow;
      content.querySelector('.fp-align').onchange = applyNow;
      content.querySelector('.fp-vn input:checked') && (content.querySelector('.fp-vn').onchange = applyNow);
    }
    // 탭
    for (const t of targets) {
      const b = document.createElement('button');
      b.dataset.t = t.id; b.textContent = t.name;
      b.classList.toggle('on', t.id === 'body');
      tb.appendChild(b);
    }
    tb.onclick = (ev) => { const b = ev.target.closest('button'); if (b) showTarget(b.dataset.t); };
    body.appendChild(tb);

    // 공통 + 테마 + 절 줄바꿈
    const common = document.createElement('div');
    common.className = 'fp-common';
    const f = Fmt.value();
    common.innerHTML = `
      <div class="fp-row"><label>색 테마</label><select id="fp-theme">
        <option value="system" ${f.theme === 'system' ? 'selected' : ''}>시스템 따라가기</option>
        <option value="light" ${f.theme === 'light' ? 'selected' : ''}>밝게</option>
        <option value="dark" ${f.theme === 'dark' ? 'selected' : ''}>어둡게</option>
        <option value="sepia" ${f.theme === 'sepia' ? 'selected' : ''}>세피아</option>
      </select></div>
      <div class="fp-row"><label>검색어 강조색</label><input id="fp-hl" type="color" value="${esc(f.searchHl)}"></div>
      <label><input id="fp-lb" type="checkbox" ${f.lineBreak ? 'checked' : ''}> 절마다 줄바꿈</label>
      <div class="fp-row"><label>서식 묶음</label>
        <select id="fp-preset"><option value="">—</option>${Fmt.presetNames().map((n) => `<option>${esc(n)}</option>`).join('')}</select>
        <input id="fp-preset-name" placeholder="이름" size="12">
        <button id="fp-save">저장</button><button id="fp-load">불러오기</button><button id="fp-del">삭제</button>
        <button id="fp-default" title="기본값으로">기본값으로</button>
      </div>`;
    body.appendChild(common);
    body.appendChild(content);

    const refreshPreset = () => {
      const s = common.querySelector('#fp-preset');
      s.innerHTML = `<option value="">—</option>` + Fmt.presetNames().map((n) => `<option>${esc(n)}</option>`).join('');
    };
    common.querySelector('#fp-theme').onchange = (ev) => { Fmt.set({ theme: ev.target.value }); };
    common.querySelector('#fp-hl').oninput = (ev) => { Fmt.set({ searchHl: ev.target.value }); };
    common.querySelector('#fp-lb').onchange = (ev) => { Fmt.set({ lineBreak: ev.target.checked }); };
    common.querySelector('#fp-save').onclick = () => { const n = common.querySelector('#fp-preset-name').value.trim(); if (n) { Fmt.savePreset(n); refreshPreset(); } };
    common.querySelector('#fp-load').onclick = () => { const n = common.querySelector('#fp-preset').value; if (n) { Fmt.loadPreset(n); redraw(); renderAll(); } };
    common.querySelector('#fp-del').onclick = async () => { const n = common.querySelector('#fp-preset').value; if (n && (await confirm(`"${n}" 묶음을 지웁니다.`))) { Fmt.deletePreset(n); refreshPreset(); } };
    common.querySelector('#fp-default').onclick = () => { Fmt.resetToDefault(); redraw(); renderAll(); };

    showTarget('body');
  }

  // 글꼴 출처 표시(서랍 맨 아래 작은 글씨)
  const srcLine = document.createElement('div');
  srcLine.className = 'fp-src';
  srcLine.textContent = '글꼴: 나눔글꼴(NAVER, SIL OFL) · 서울서체(서울특별시, 공공누리 제1유형)';
  body.appendChild(srcLine);

  const head = host.querySelector('.fp-head');
  if (head) {
    head.querySelector('.fp-close').onclick = () => { host.hidden = true; };
    head.parentNode.insertBefore(body, head.nextSibling);
  } else {
    host.appendChild(body);
  }
}

window.FormatUI = {
  render(el) {
    const again = () => renderFormatInto(el, 'all', { head: false, redraw: again });
    again();
  },
};

$('#format-btn').onclick = () => { if (formatHost && !formatHost.hidden) formatHost.hidden = true; else openFormat(); };
Layout.setOpenPanelFormat(openPanelFormat);

// Esc 로 서식 서랍·메모 대화 상자·절 메뉴·메모 말풍선 닫기
function closeFormat() { if (formatHost) formatHost.hidden = true; }
window.addEventListener('keydown', (ev) => { if (ev.key === 'Escape') { if (formatHost && !formatHost.hidden) closeFormat(); if (memoDialog && !memoDialog.hidden) closeMemoDialog(); if (ctxMenu && !ctxMenu.hidden) hideVerseMenu(); if (window.__memoBubble) hideMemoBubble(); } });

// ---- 단축키: ⌘+ / ⌘- / ⌘0 (활성 패널 우선, 없으면 본문 공통)
function activePanel() {
  const el = document.activeElement;
  const pane = el && el.closest ? el.closest('.p-pane') : null;
  return pane ? Layout.panelById(pane.dataset.pid) : null;
}
window.addEventListener('keydown', (ev) => {
  if (!(ev.metaKey || ev.ctrlKey)) return;
  if (ev.key === '=' || ev.key === '+') { ev.preventDefault(); Fmt.bump(activePanel(), 1); }
  else if (ev.key === '-') { ev.preventDefault(); Fmt.bump(activePanel(), -1); }
  else if (ev.key === '0') { ev.preventDefault(); Fmt.resetSize(activePanel()); }
});

// ---- 단축키: ⌘L 구절 이동, ⌘F 검색 탭, ⌘1~5 화면 전환, ⌘, 설정, ←/→ 이전·다음 장
function editingFocus() {
  const a = document.activeElement;
  return a && (a.matches('input,textarea,select') || a.isContentEditable);
}
window.addEventListener('keydown', (ev) => {
  const mod = ev.metaKey || ev.ctrlKey;
  if (mod) {
    const k = ev.key.toLowerCase();
    if (k === 'l') { ev.preventDefault(); showView('bible'); $('#goto').focus(); $('#goto').select(); return; }
    if (k === 'f') { ev.preventDefault(); showView('search'); $('#q').focus(); $('#q').select(); return; }
    // Ctrl+, : 설정 화면
    if (ev.key === ',' || ev.code === 'Comma') { ev.preventDefault(); showView('settings'); return; }
    if (/^[1-5]$/.test(ev.key)) {
      ev.preventDefault();
      const v = { '1': 'bible', '2': 'search', '3': 'articles', '4': 'settings', '5': 'study' }[ev.key];
      showView(v);
      return;
    }
    return;
  }
  // ←/→: 입력 칸에 초점이 없을 때만 이전·다음 장
  if (ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
    if (editingFocus()) return;
    if (state.view !== 'bible') return;
    ev.preventDefault();
    if (ev.key === 'ArrowLeft') $('#prev').click(); else $('#next').click();
  }
});

// ---- 인용 복사 (2,000자 제한)
$('#cite').onclick = async () => {
  if (!state.sel.size) return alert('복사할 절을 누르세요. (Shift+누르기로 범위 선택)');
  const vs = [...state.sel].sort((a, b) => a - b);
  const first = state.vers[0];
  const vname = (state.versions.find((v) => v.id === first) || {}).name || first;
  const rows = await cached(loadRows, state.vers);
  const tmp = document.createElement('div');
  let text = vs.map((v) => { const r = rows.find((x) => x.v === v); const t = r && (r.texts.find((x) => x.ver === first) || r.texts[0]); tmp.innerHTML = t ? t.html : ''; return `${v} ${tmp.textContent.trim()}`; }).join('\n');
  const range = vs.length > 1 ? `${vs[0]}-${vs[vs.length - 1]}` : vs[0];
  const cite = `\n— ${bookName(state.bk)} ${state.ch}:${range} (${vname})`;
  if (text.length + cite.length > 2000) text = text.slice(0, 2000 - cite.length - 1) + '…';
  await navigator.clipboard.writeText(text + cite);
  const lab = $('#cite .cite-lab') || $('#cite');
  lab.textContent = '복사했습니다';
  setTimeout(() => (lab.textContent = '인용 복사'), 1500);
};

// ---- 구절 이동·검색
async function go(input) {
  if (!state.books.length) return false;
  const r = await invoke('goto_ref', { input });
  if (!r) return false;
  [state.bk, state.ch] = r; showView('bible'); await openChapter(r[2] || null); return true;
}
$('#goto').addEventListener('keydown', async (ev) => { if (ev.key === 'Enter' && !(await go($('#goto').value))) $('#goto').style.borderColor = 'var(--err)'; else $('#goto').style.borderColor = ''; });
async function doSearch() {
  const q = $('#q').value.trim(); if (!q) return;
  if (await go(q)) return;
  const area = $('#area').value;
  const hits = await invoke('search_text', { q, area, vers: state.vers }).catch((x) => { $('#results').innerHTML = `<p class="err">${esc(x)}</p>`; return null; });
  if (!hits) return;
  renderSearchHits($('#results'), hits, q, area);
}
$('#dosearch').onclick = doSearch;
$('#q').addEventListener('keydown', (ev) => ev.key === 'Enter' && doSearch());

// ---- 검색 결과 화면: 검색어 강조(서식 강조색)·책별 건수·책으로 거르기·빈 결과 안내
// 검색어를 여러 낱말로 나눠 부분 일치도 강조한다(정규식 특수문자는 문자로).
function hlWords(text, q) {
  let html = esc(text).replace(/\[([^\]]*)\]/g, '<mark>$1</mark>'); // 백엔드가 [..] 로 표시한 일치 구간
  const words = String(q || '').trim().split(/\s+/).filter((w) => w.length > 1);
  if (!words.length) return html;
  // 이미 <mark> 안은 건너뛰고 텍스트 부분만 다시 강조한다.
  const re = new RegExp(words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|'), 'gi');
  return html.replace(/(<mark>.*?<\/mark>)|([\s\S]*?)(?=<mark>|<\/mark>|$)/g, (m, mark, txt) => {
    if (mark) return mark;
    return txt.replace(re, (s) => `<mark>${s}</mark>`);
  });
}
function bookSummary(hits) {
  const m = new Map();
  for (const h of hits) {
    if (h.area === 'article') { const k = '소논문'; m.set(k, (m.get(k) || 0) + 1); continue; }
    const name = bookName(h.bk);
    m.set(name, (m.get(name) || 0) + 1);
  }
  return [...m.entries()].sort((a, b) => b[1] - a[1]);
}
// 검색 처음 화면(빈 화면 규칙): 안내 한 문장 + 예시 칩 3개
function renderSearchEmpty() {
  const box = $('#results');
  box.innerHTML = `<div class="empty"><span class="empty-ico">${ic('search', 32)}</span><p>낱말이나 구절을 넣어 찾아보세요</p><div class="empty-chips">${['은혜', '요 3:16', '하나님의 나라'].map((w) => `<button type="button" class="chip" data-eg="${esc(w)}">${esc(w)}</button>`).join('')}</div></div>`;
  box.querySelectorAll('[data-eg]').forEach((b) => (b.onclick = () => { $('#q').value = b.dataset.eg; doSearch(); }));
}
function renderSearchHits(container, hits, q, area) {
  container.textContent = '';
  const vname = VNAME();
  if (!hits.length) {
    container.innerHTML = `<div class="sr-empty"><p>결과가 없습니다.</p><p class="muted">다른 검색어로 다시 시도하거나, 검색 범위를 바꿔 보세요.</p></div>`;
    return;
  }
  const summary = bookSummary(hits);
  const bookBtns = `<button class="chip sr-filter on" data-filter="__all">전체 <span class="n">${hits.length}</span></button>` +
    summary.map(([name, n]) => `<button class="chip sr-filter" data-filter="${esc(name)}">${esc(name)}<span class="n">${n}</span></button>`).join('');
  container.innerHTML = `<div class="sr-filter-bar">${bookBtns}</div><div class="sr-list"></div>`;
  const list = container.querySelector('.sr-list');
  const draw = (filter) => {
    const show = hits.filter((h) => filter === '__all' || (h.area === 'article' ? '소논문' : bookName(h.bk)) === filter);
    const frag = document.createDocumentFragment();
    hits.forEach((h, i) => {
      if (filter !== '__all' && (h.area === 'article' ? '소논문' : bookName(h.bk)) !== filter) return;
      const d = document.createElement('div');
      d.className = 'hit';
      d.dataset.i = i; d.dataset.bk = h.area === 'article' ? '' : String(h.bk);
      d.innerHTML = `<b>${h.area === 'article' ? '소논문 ' + esc(h.ref_) : esc(bookName(h.bk)) + ' ' + h.ch + (h.v ? ':' + h.v : '')}</b> <span class="tag">${esc(h.area === 'bible' ? vname[h.src] || h.src : h.src)}</span><div>${hlWords(h.snippet, q)}</div>`;
      frag.appendChild(d);
    });
    list.innerHTML = ''; list.appendChild(frag);
  };
  draw('__all');
  container.querySelector('.sr-filter-bar').onclick = (ev) => {
    const b = ev.target.closest('.sr-filter'); if (!b) return;
    container.querySelectorAll('.sr-filter').forEach((x) => x.classList.toggle('on', x === b));
    draw(b.dataset.filter);
  };
  list.onclick = (ev) => {
    const d = ev.target.closest('.hit'); if (!d) return;
    const h = hits[+d.dataset.i];
    if (h.area === 'article') { showView('articles'); openArticle(h.note_id, h.ref_); return; }
    state.bk = h.bk || state.bk; state.ch = h.ch || 1; showView('bible'); openChapter(h.v || null);
  };
  void area;
}

// ---- 소논문 (좌측 목록, 우측 본문)
let _articles = [];
let _articleSel = null;
async function loadArticles() {
  _articles = await invoke('articles').catch(() => []);
  const listEl = $('#articlelist');
  listEl.innerHTML = _articles.length ? _articles.map((a) => `<div class="hit" data-id="${a.id}" data-t="${esc(a.title)}" data-src="${esc(a.src_name)}" data-sec="${esc(a.section)}" data-chars="${a.chars}"><b>${esc(a.title)}</b> <span class="tag">${esc(a.src_name)}</span> <span class="muted">${esc(a.section)} · ${a.chars.toLocaleString()}자</span></div>`).join('') : '<p class="muted">소논문 자료가 없습니다. 「설정 > 자료」에서 주석·소논문 자료를 받으면 이곳에 목록이 나옵니다.</p>';
  listEl.querySelectorAll('.hit').forEach((h) => h.classList.toggle('sel', +h.dataset.id === _articleSel));
}
$('#articlelist').addEventListener('click', (ev) => { const d = ev.target.closest('.hit'); if (d) openArticle(+d.dataset.id, d.dataset.t, { src: d.dataset.src, sec: d.dataset.sec, chars: +d.dataset.chars }); });
// 목록 거르기(화면에서만 걸러 낸다. 자료·저장은 그대로)
$('#article-filter').addEventListener('input', (ev) => {
  const q = ev.target.value.trim().toLowerCase();
  document.querySelectorAll('#articlelist .hit').forEach((h) => { h.hidden = !!q && !h.textContent.toLowerCase().includes(q); });
});
async function openArticle(id, title, meta) {
  _articleSel = id;
  const listEl = $('#articlelist');
  listEl.querySelectorAll('.hit').forEach((h) => h.classList.toggle('sel', +h.dataset.id === id));
  const body = await invoke('article_body', { id }).catch((x) => `<p class="err">${esc(x)}</p>`);
  const metaHtml = meta ? `<div id="article-meta">${esc(meta.src || '')}${meta.sec ? ' · ' + esc(meta.sec) : ''}${meta.chars ? ' · ' + meta.chars.toLocaleString() + '자' : ''}</div>` : '';
  $('#articlebody').innerHTML = `<div id="article-title">${esc(title || '')}</div>${metaHtml}<div class="art-body fmt-body">${articleBodyHtml(body)}</div>`;
}


// ---- 초기화
attachPanelEvents();
Layout.init(document.querySelector('#panes'), {
  renderAll,
  renderPanel,
  panelTitle,
  onLinkChange: (panel) => { if (panel.kind === 'body') renderBody(panel); else renderPanel(panel); },
});
Fmt.apply();
toolbarName();
buildPanelMenu();
boot();


// ---- 자동 업데이트(Rust 가 하루 한 번 조용히 확인·내려받음. 재시작은 사용자가 누를 때만)
function updRender(st) {
  if (!st) return;
  $('#updver').textContent = '지금 버전 v' + st.current;
  if (st.portable) {
    $('#updcheck').hidden = true;
    $('#updgo').hidden = true;
    // 포터블판은 업데이트를 하지 않으므로 GitHub 주소 접이도 숨긴다.
    const fold = $('#updtokfold');
    if (fold) fold.hidden = true;
    $('#updmsg').textContent = '포터블판은 자동 업데이트를 하지 않습니다. 새 판은 받은 곳(구글 드라이브)에서 다시 받으세요.';
    return;
  }
  $('#updcheck').hidden = false;
  { const fold = $('#updtokfold'); if (fold) fold.hidden = false; }
  const ready = st.status === 'ready';
  $('#updgo').hidden = !ready;
  $('#updgo').textContent = '새 판 v' + st.version + ' 준비됨 — 지금 다시 시작';
  $('#updmsg').textContent = ready ? '' : (st.message || '');
}
async function updRefresh() { try { updRender(await invoke('update_status')); } catch (_) {} }
$('#updcheck').onclick = async () => {
  $('#updcheck').disabled = true; $('#updmsg').textContent = '확인 중…';
  try { updRender(await invoke('update_check')); } catch (x) { $('#updmsg').textContent = '업데이트를 확인하지 못했습니다.'; }
  $('#updcheck').disabled = false;
};
$('#updgo').onclick = async () => {
  if (!(await confirm('앱을 닫고 새 판으로 바꿔 다시 시작합니다. 편집 중인 메모가 있으면 먼저 저장해 주세요. 지금 다시 시작할까요?'))) return;
  try { await invoke('update_install'); } catch (x) { $('#updmsg').textContent = String(x); }
};
$('#updtokensave').onclick = async () => {
  try { await invoke('update_set_token', { url: $('#updtoken').value }); $('#updtoken').value = ''; $('#updmsg').textContent = '저장했습니다.'; } catch (x) { $('#updmsg').textContent = String(x); }
};
listen('update-progress', (ev) => { const p = ev.payload || {}; $('#updmsg').textContent = p.total ? `새 판 받는 중 ${Math.floor((p.done * 100) / p.total)}%` : '새 판 받는 중…'; });
listen('update-ready', (ev) => updRender(ev.payload));
updRefresh();
