// 설계도 지우기(계정 서버·이 PC 로컬)와 연구 동기화(syncStudies)가 지운 설계도를 되살리지 않는지 확인한다.
// 실행: node --test tests/plan-delete.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const read = (p) => fs.readFileSync(new URL('../' + p, import.meta.url), 'utf8');

function makeStorage(init = {}) {
  const map = new Map(Object.entries(init));
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
  };
}

function loadPlanHost({ loggedIn = true, role = 'member', confirmResult = true, initialLocal = [] } = {}) {
  const calls = [];
  const localStorage = makeStorage({
    'theolib.plan.plans': JSON.stringify(initialLocal),
  });
  const window = {
    addEventListener() {},
    confirm: async () => confirmResult,
    __TAURI__: {
      core: {
        invoke: async (cmd, args) => {
          calls.push({ cmd, args });
          if (cmd === 'web_status') return { logged_in: loggedIn, role };
          if (cmd === 'web_api') return { status: 200, body: { ok: true } };
          return {};
        },
      },
    },
  };
  const document = { readyState: 'complete', querySelector: () => null };
  vm.runInNewContext(read('ui/plan-host.js'), { window, document, localStorage });
  return { host: window.PlanHost.host, calls, localStorage };
}

test('계정 로그인 상태에서는 deletePlan 이 /api/me/plans delete 를 부른다', async () => {
  const { host, calls } = loadPlanHost({ loggedIn: true, role: 'special' });
  const r = await host.deletePlan('p_test_1');
  assert.equal(r.ok, true);
  const del = calls.find((c) => c.cmd === 'web_api' && c.args.path === '/api/me/plans');
  assert.ok(del);
  assert.equal(del.args.method, 'POST');
  assert.equal(del.args.path, '/api/me/plans');
  assert.equal(del.args.body.action, 'delete');
  assert.equal(del.args.body.id, 'p_test_1');
});

test('이 PC 로컬 상태에서는 deletePlan 이 localStorage 에서만 지운다', async () => {
  const { host, calls, localStorage } = loadPlanHost({
    loggedIn: false,
    initialLocal: [{ id: 'p_local_1', title: '로컬 시험' }, { id: 'p_local_2', title: '남길 것' }],
  });
  const r = await host.deletePlan('p_local_1');
  assert.equal(r.ok, true);
  assert.equal(calls.some((c) => c.cmd === 'web_api'), false);
  const left = JSON.parse(localStorage.getItem('theolib.plan.plans'));
  assert.deepEqual(left.map((x) => x.id), ['p_local_2']);
});

test('syncStudies 는 이미 saved 표시된 연구 설계도를 다시 넣지 않는다', async () => {
  const window = { addEventListener() {}, matchMedia: () => ({ matches: false }) };
  const document = { createElement: () => ({}) };
  vm.runInNewContext(read('ui/plan.js'), { window, document });

  let savedPlans = [];
  let marked = [];
  const studyJob = {
    id: 'app-test-1',
    turns: [
      { kind: 'report', status: 'done', md: '본문' },
      {
        kind: 'plan',
        status: 'done',
        plan_id: 'p12345',
        plan_saved: '',
        plan: { id: 'p12345', title: '[시험] 연구 설계도', ref: '요 3:16', branches: [] },
      },
    ],
  };

  const host = {
    async listStudies() {
      return [{
        id: studyJob.id,
        plans: [{ ti: 1, plan_id: 'p12345', status: 'done', saved: studyJob.turns[1].plan_saved }],
      }];
    },
    async getStudy() { return studyJob; },
    async hasPlan(id) { return savedPlans.some((p) => p.id === id); },
    async getPlan(id) { return savedPlans.find((p) => p.id === id) || null; },
    async savePlan(plan) { savedPlans.push(plan); return { ok: true }; },
    async deletePlan(id) { savedPlans = savedPlans.filter((p) => p.id !== id); return { ok: true }; },
    async studyPlanSaved(id, ti, pid) {
      marked.push({ id, ti, pid });
      studyJob.turns[ti].plan_saved = pid;
      return { ok: true };
    },
  };

  // 첫 동기화: 아직 saved 가 비어 있어 1개 들어온다.
  const n1 = await window.SermonPlan.syncStudies(host);
  assert.equal(n1, 1);
  assert.equal(savedPlans.length, 1);
  assert.equal(marked.length, 1);

  // 사용자가 설계도를 지웠다.
  await host.deletePlan('p12345');
  assert.equal(savedPlans.length, 0);

  // 목록을 다시 열 때 syncStudies 가 돌아도 saved 표시가 있으므로 다시 생기지 않는다.
  const n2 = await window.SermonPlan.syncStudies(host);
  assert.equal(n2, 0);
  assert.equal(savedPlans.length, 0);
});
