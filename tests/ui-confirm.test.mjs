// 앱에서는 대화상자 플러그인이 window.confirm 을 '약속'(비동기)으로 바꿔 놓는다.
// 권한(dialog:allow-message)이 없으면 거절되어 설계도가 안 지워지고, await 가 빠지면 묻지 않고 지운다.
// 실행: node --test tests/ui-confirm.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const read = (p) => fs.readFileSync(new URL('../' + p, import.meta.url), 'utf8');

test('창 권한에 확인·알림 창이 있다', () => {
  const cap = JSON.parse(read('src-tauri/capabilities/default.json'));
  assert.ok(cap.permissions.includes('dialog:allow-message'));
});

test('ui 의 모든 confirm 호출은 await 한다', () => {
  const bad = [];
  for (const name of fs.readdirSync(new URL('../ui/', import.meta.url))) {
    if (!name.endsWith('.js')) continue;
    read('ui/' + name).split('\n').forEach((line, i) => {
      for (const m of line.matchAll(/\bconfirm\(/g)) {
        const before = line.slice(0, m.index);
        // plan.js 는 await P_(host.confirm(…)) 로 부른다.
        if (!/await (window\.)?$/.test(before) && !/await P_\(host\.$/.test(before)) bad.push(`${name}:${i + 1}`);
      }
    });
  }
  assert.deepEqual(bad, []);
});

test('설계도 host.confirm 은 비동기 window.confirm 의 답(예·아니오)을 그대로 준다', async () => {
  let answer = false;
  const window = { addEventListener() {}, confirm: async () => answer };
  const document = { readyState: 'complete', querySelector: () => null };
  vm.runInNewContext(read('ui/plan-host.js'), { window, document });
  const { host } = window.PlanHost;
  assert.equal(await host.confirm('지울까요?'), false);
  answer = true;
  assert.equal(await host.confirm('지울까요?'), true);
});
