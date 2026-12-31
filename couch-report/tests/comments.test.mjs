import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright-core';
import { pageShell } from '../../couch-review/scripts/page.mjs';
import { commentsScript } from '../../couch-comments/load.mjs';
import { parseDocument } from '../scripts/lib/document.mjs';
import { renderHtml } from '../scripts/lib/render-html.mjs';
import { loadRules, runChecks } from '../scripts/lib/rules.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const dir = mkdtempSync(join(tmpdir(), 'couch-comments-'));
const { profile } = await loadRules();
const perf = (edit = () => {}) => {
  const report = JSON.parse(readFileSync(join(root, 'tests/fixtures/perf.json'), 'utf8'));
  report.document.output.target = 'artifact';
  edit(report);
  return report;
};
const PHONE = { viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true };
const DESKTOP = { viewport: { width: 1280, height: 900 } };
const AT = '2026-12-01T00:00:00.000Z';

function stub({ seed, user, dbError }) {
  const docs = new Map(Object.entries(seed));
  const watchers = [];
  const copy = (v) => JSON.parse(JSON.stringify(v));
  const merge = (a, b) => {
    const out = { ...a };
    for (const [k, v] of Object.entries(b)) out[k] = v && typeof v === 'object' && !Array.isArray(v) ? merge(out[k] ?? {}, v) : v;
    return out;
  };
  const snapDoc = (path) => ({ id: path.split('/').pop(), exists: docs.has(path), data: () => (docs.has(path) ? copy(docs.get(path)) : undefined), metadata: { fromCache: false } });
  const snapOf = (path) => (path.split('/').length % 2 === 0
    ? snapDoc(path)
    : { docs: [...docs.keys()].filter((k) => k.startsWith(`${path}/`)).map(snapDoc), metadata: { fromCache: false } });
  const emit = () => watchers.forEach(({ path, next }) => next(snapOf(path)));
  const write = async (fn) => {
    if (window.failWrites) throw Object.assign(new Error('refused'), { code: 'unavailable' });
    fn();
    setTimeout(emit);
  };
  const watch = (path) => (next) => { watchers.push({ path, next }); setTimeout(() => next(snapOf(path))); };
  const doc = (path) => ({
    update: (data) => write(() => docs.set(path, merge(docs.get(path), data))),
    set: (data) => write(() => docs.set(path, data)),
    delete: () => write(() => docs.delete(path)),
    onSnapshot: watch(path),
  });
  let n = 0;
  window.stored = () => Object.fromEntries(docs);
  const db = { doc, collection: (path) => ({ doc: (id) => doc(`${path}/${id}`), add: (data) => write(() => docs.set(`${path}/new${++n}`, data)), onSnapshot: watch(path) }) };
  const viewer = user && {
    id: async () => user.id,
    isOwner: async () => user.owner,
    can: async () => user.writable,
    profiles: async (ids) => Object.fromEntries(ids.map((id) => [id, { name: id === 'u-kim' ? 'Kim' : '' }])),
  };
  window.claude = { use: async (name) => {
    if (dbError && name === 'db') throw Object.assign(new Error('db unavailable'), { code: dbError });
    return ({ db, user: viewer })[name] ?? null;
  } };
}

let browser;
before(async () => { browser = await chromium.launch(); });
after(() => browser?.close());

async function open(file, { seed = {}, user = { id: 'u-me', owner: true, writable: true }, device = DESKTOP, hash = '', claude = true, dbError } = {}) {
  const context = await browser.newContext(device);
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('**/*', (route) => (route.request().url().startsWith('file:') ? route.continue() : route.abort()));
  if (claude) await page.addInitScript(stub, { seed, user, dbError });
  await page.goto(pathToFileURL(file).href + hash);
  const stored = async () => Object.entries(await page.evaluate(() => window.stored())).filter(([k]) => k.startsWith('comments/')).map(([, v]) => v);
  return { page, errors, stored, close: () => context.close() };
}
const fits = (page) => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);

// 저장 버튼 한가운데를 눌렀을 때 실제로 그 버튼이 눌리는지 본다.
const saveReachable = (page) => page.locator('.cc-composer .cc-btn.primary').evaluate((n) => {
  const r = n.getBoundingClientRect();
  return n.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
});

function reportFile(name, report = perf()) {
  const path = join(dir, `${name}.html`);
  writeFileSync(path, renderHtml(report, profile));
  return path;
}

test('the comment layer exists only in artifact output and is the one script the checks accept', async () => {
  const file = renderHtml(perf((r) => { r.document.output.target = 'file'; }), profile);
  assert.doesNotMatch(file, /<script|data-c=/);
  const html = renderHtml(perf(), profile);
  const scriptErrors = async (source) => (await runChecks({ kind: 'html', file: 'x.html', doc: parseDocument('x.html', source) }, 'static')).diagnostics.filter((d) => d.ruleId === 'DESIGN-010').length;
  assert.equal(html.match(/<script>/g).length, 1);
  assert.equal(await scriptErrors(html), 0);
  assert.equal(await scriptErrors(html.replace('</script>', ' </script>')), 1);
  assert.equal(await scriptErrors(html.replace('<script>', '<script src="https://example.com/x.js">')), 1);
  assert.equal(await scriptErrors(html.replace('</body>', '<script>1</script></body>')), 1);
  assert.doesNotMatch(commentsScript(), /__COUCH/);
});

test('every block a reader can comment on has one anchor made of report.json ids', () => {
  const anchors = [...renderHtml(perf(), profile).matchAll(/ data-c="([^"]+)"/g)].map((m) => m[1]);
  assert.equal(new Set(anchors).size, anchors.length);
  for (const anchor of ['document/name', 'summaryRefs/f-time-drop', 'recommendationRefs/a-cache', 'sections/sec-time', 'subsections/sub-trend', 'findings/f-time-drop', 'tables/t-time', 'tables/t-time/rows/row-after', 'charts/ch-time', 'actions/a-cache/do', 'actions/a-cache/effect', 'actions/a-cache/conditions', 'actions/a-cache/status', 'sources/src-runlog']) {
    assert.ok(anchors.includes(anchor), anchor);
  }
});

test('report without claude adds nothing to the page', async () => {
  const { page, errors, close } = await open(reportFile('plain'), { claude: false });
  assert.equal(await page.locator('.cc-fab, .cc, #cc-style').count(), 0);
  assert.deepEqual(errors, []);
  await close();
});

test('report on a phone: pick a block, write, reply, resolve, reopen from the list', async () => {
  const { page, errors, stored, close } = await open(reportFile('phone'), { device: PHONE });
  const block = page.locator('[data-c="findings/f-time-drop"]');
  await page.locator('body.cc-on').waitFor();
  await block.tap({ position: { x: 60, y: 8 } });
  assert.equal(await page.locator('.cc-composer').count(), 0, 'one tap does not open the keyboard');
  await page.getByRole('button', { name: '여기에 코멘트' }).tap();
  const box = page.locator('.cc-composer textarea');
  assert.equal(await box.evaluate((n) => n === document.activeElement && getComputedStyle(n).fontSize), '16px');
  assert.ok(await fits(page));
  assert.ok(await saveReachable(page));
  await box.fill('  기간을 함께 적어 주세요  ');
  await page.locator('.cc-composer').getByRole('button', { name: '저장' }).tap();
  await block.locator('.cc-item').waitFor();
  const [first] = await stored();
  assert.deepEqual({ ...first, at: '', quote: '' }, { anchor: 'findings/f-time-drop', quote: '', uid: 'u-me', body: '기간을 함께 적어 주세요', at: '', done: false });
  assert.match(first.quote, /^정산 배치 평균 처리 시간 240ms에서 180ms로 25% 감소/);
  assert.doesNotMatch(first.quote, /기간을 함께/);
  assert.equal(await page.locator('.cc-chip').first().textContent(), '반영 대기');

  await block.getByRole('button', { name: '답글' }).first().tap();
  await block.locator('textarea').fill('표에도요');
  await block.getByRole('button', { name: '답글 달기' }).tap();
  await block.locator('.cc-reply').waitFor();
  assert.deepEqual(Object.values((await stored())[0].replyMap).map(({ by, uid, body }) => ({ by, uid, body })), [{ by: '나', uid: 'u-me', body: '표에도요' }]);

  await block.getByRole('button', { name: '해결', exact: true }).tap();
  await block.locator('.cc-badge.done').waitFor();
  assert.equal((await stored())[0].done, true);
  assert.equal(await block.locator('.cc-item').count(), 0, 'a resolved thread folds to a badge');
  await page.locator('.cc-fab').tap();
  await page.getByRole('button', { name: '해결됨 1' }).tap();
  assert.ok(await fits(page));
  await page.locator('.cc-row').tap();
  await block.getByRole('button', { name: '다시 열기' }).tap();
  await page.waitForFunction(() => Object.values(window.stored())[0].done === false);
  assert.deepEqual(errors, []);
  await close();
});

test('report: table rows, changed text, removed blocks and other people', async () => {
  const seed = {
    'comments/row': { anchor: 'tables/t-time/rows/row-after', quote: '최근 기간 200ms', body: '행 코멘트', at: AT, done: false, uid: 'u-kim', replyMap: { c1: { by: 'Claude', body: '확인했습니다', at: AT } } },
    'comments/gone': { anchor: 'findings/removed', quote: '지운 문장', body: '<img src=x onerror=alert(1)>', at: AT, done: false, uid: 'u-x' },
  };
  const { page, errors, stored, close } = await open(reportFile('seeded'), { seed, user: { id: 'u-me', owner: true, writable: true } });
  await page.getByText('Kim').waitFor();
  const row = page.locator('.table-wrap + .cc-thread');
  assert.match(await row.textContent(), /최근 기간 180ms.*최근 기간 200ms/s);
  assert.equal(await row.locator('.cc-chip').textContent(), '답변 도착');
  const lost = page.locator('.meta + .cc-thread');
  assert.match(await lost.textContent(), /지금 보고서에 없는 내용.*다른 사람.*지운 문장.*<img src=x/s);
  assert.equal(await row.getByRole('button', { name: '코멘트 수정' }).count(), 0, 'the owner may delete but not rewrite another person’s comment');
  await row.getByRole('button', { name: '코멘트 삭제' }).click();
  assert.equal((await stored()).length, 2);
  await row.getByRole('button', { name: '한 번 더 눌러 삭제' }).click();
  await page.waitForFunction(() => Object.keys(window.stored()).length === 1);
  assert.deepEqual(errors, []);
  await close();
});

test('report: a comment on a chart keeps its icons the size and colour they have on a sentence', async () => {
  const report = perf();
  const finding = `findings/${report.findings[0].id}`;
  const chart = `charts/${report.charts[0].id}`;
  const note = (anchor) => ({ anchor, quote: '', body: '코멘트', at: AT, done: false, uid: 'u-me' });
  const { page, errors, close } = await open(reportFile('icons', report), { seed: { 'comments/a': note(finding), 'comments/b': note(chart) } });
  const icon = (anchor) => page.locator(`[data-c="${anchor}"] .cc-icon svg`).first().evaluate((n) => [getComputedStyle(n).width, getComputedStyle(n).height, getComputedStyle(n).color]);
  await page.locator(`[data-c="${chart}"] .cc-icon svg`).first().waitFor();
  assert.deepEqual(await icon(chart), await icon(finding));
  const [drawn, figure] = await page.locator(`[data-c="${chart}"]`).evaluate((n) => [n.querySelector(':scope > svg').getBoundingClientRect().width, n.getBoundingClientRect().width]);
  assert.ok(drawn > figure / 2, `the chart still fills its figure: ${drawn} of ${figure}`);
  assert.deepEqual(errors, []);
  await close();
});

test('report: a failed save keeps the text, a draft survives a reload, a read-only viewer cannot write', async () => {
  const path = reportFile('drafts');
  const { page, errors, stored, close } = await open(path);
  await page.locator('body.cc-on').waitFor();
  const heading = page.locator('[data-c="sections/sec-time"]');
  await heading.click();
  const box = page.locator('.cc-composer textarea');
  await box.fill('쓰던 글');
  await page.evaluate(() => { window.failWrites = true; });
  await box.press('Shift+Enter');
  await page.getByText('저장하지 못했습니다(unavailable)').waitFor();
  assert.equal(await box.inputValue(), '쓰던 글');
  await page.reload();
  await page.locator('body.cc-on').waitFor();
  await heading.click();
  assert.equal(await box.inputValue(), '쓰던 글');
  await box.press('Shift+Enter');
  await page.locator('.cc-item').waitFor();
  assert.equal((await stored()).length, 1);
  assert.deepEqual(errors, []);
  await close();

  const reader = await open(path, { seed: { 'comments/a': { anchor: 'sections/sec-time', body: 'x', at: AT, done: false } }, user: { id: 'u-r', owner: false, writable: false } });
  await reader.page.locator('.cc-item').waitFor();
  await reader.page.locator('[data-c="sections/sec-time"]').click();
  assert.equal(await reader.page.locator('.cc-composer, .cc-item .cc-btn').count(), 0);
  await reader.close();
});

function reviewPage(lines = [[' ', 1, 1, 'one'], ['-', 2, 0, 'two'], ['+', 0, 2, 'TWO'], [' ', 3, 3, 'three']], name = 'review', configure = () => {}) {
  const fid = 'f0000000a';
  const hunks = [{ h: '@@ -1,3 +1,3 @@', ctx: '', lines }];
  const data = { generatedAt: AT, repo: 'sample', branch: 'main', head: 'abc1234', refs: null, context: [], files: [{ id: fid, path: 'a.txt', status: 'M', add: lines.filter(([t]) => t === '+').length, del: lines.filter(([t]) => t === '-').length, binary: false, hash: 'h1', hunks }] };
  configure(data);
  const html = pageShell().replace('/*__DATA__*/', () => JSON.stringify(data));
  const file = join(dir, `${name}.html`);
  writeFileSync(file, `<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${html}`);
  return { file, fid };
}

test('couch-review keeps its document shape, old replies, folds and line threads on the shared module', async () => {
  const { file, fid } = reviewPage();
  const seed = {
    'comments/old': { fid, path: 'a.txt', side: 'n', line: 1, code: 'uno', body: '옛 코멘트', at: AT, done: false, replies: [{ by: 'Claude', body: '옛 답글', at: AT }, { by: '나', body: '둘째', at: AT }] },
    'comments/lost': { fid, path: 'a.txt', side: 'n', line: 99, code: 'gone', body: '잃은 줄', at: AT, done: true, doneAt: AT },
  };
  for (const device of [DESKTOP, PHONE]) {
    const { page, errors, stored, close } = await open(file, { seed, device, user: null, hash: `#${fid}` });
    const press = (locator) => (device === PHONE ? locator.tap() : locator.click());
    const old = page.locator(`#${fid}-n1 + .cc-thread`);
    await old.waitFor();
    assert.match(await old.textContent(), /uno.*옛 코멘트.*옛 답글.*둘째/s);
    assert.match(await page.locator('#diff > .cc-thread').first().textContent(), /줄을 찾지 못한 코멘트.*99행/s);

    for (const top of await old.locator('.cc-head').all()) {
      assert.ok(await top.evaluate((n) => n.scrollWidth <= n.clientWidth), 'the icons stay inside the comment header');
    }
    await press(old.getByRole('button', { name: '답글 수정' }).nth(1));
    await old.locator('textarea').fill('둘째 고침');
    await press(old.getByRole('button', { name: '저장' }));
    await page.getByText('둘째 고침').waitFor();
    assert.deepEqual((await stored())[0].replies.map((r) => r.body), ['옛 답글', '둘째 고침']);

    await press(page.locator(`#${fid}-n2 .c`).first());
    assert.ok(await saveReachable(page));
    await page.locator('.cc-composer textarea').fill('대문자 이유?');
    await page.locator('.cc-composer textarea').press('Shift+Enter');
    await page.locator(`#${fid}-n2 + .cc-thread`).waitFor();
    const added = (await stored()).find((c) => c.body === '대문자 이유?');
    assert.deepEqual({ ...added, at: '' }, { fid, path: 'a.txt', side: 'n', line: 2, code: 'TWO', body: '대문자 이유?', at: '', done: false });

    await press(old.getByRole('button', { name: '코멘트 접기' }));
    await press(page.locator(`#${fid}-n1 > .cc-badge`));
    await old.waitFor();
    assert.ok(await fits(page));

    await page.evaluate(() => { location.hash = ''; });
    await page.locator('.cmt-list .row').first().waitFor();
    assert.equal(await page.locator('.cmt-list .cc-chip').count(), 2);
    assert.ok(await fits(page));
    assert.deepEqual(errors, []);
    await close();
  }
});

// 실제로 그린 줄 수와 줄 이동의 결과를 확인한다. 기기별 타이머 차이에 의존하지 않는다.
const inView = async (page, id) => {
  await page.waitForFunction((id) => {
    const rect = document.getElementById(id)?.getBoundingClientRect();
    return rect && rect.top >= document.getElementById('bar').getBoundingClientRect().bottom - 1 && rect.top < innerHeight;
  }, id, { timeout: 4000 });
};
const settleFrame = (page) => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));

test('couch-review: long files keep links, references and offscreen threads without mounting the entire diff', async (t) => {
  const lines = Array.from({ length: 5000 }, (_, i) => ['+', 0, i + 1, `lookup(${i + 1})`]);
  lines[9][3] = 'lookup';
  lines[10][3] = 'lookup(argument) '.repeat(60);
  lines[4480][3] = 'function lookup() {}';
  lines[4511][3] = '외부';
  const ctx = 'f0000000b';
  const context = Array.from({ length: 1200 }, (_, i) => [' ', i + 1, i + 1, i === 992 ? 'def 외부()' : 'long argument '.repeat(8)]);
  const { file, fid } = reviewPage(lines, 'long-links', (data) => {
    data.context.push({ id: ctx, path: 'lib.py', status: 'C', ctx: true, add: 0, del: 0, hunks: [{ lines: context }] });
    data.refs = {
      paths: ['a.txt', 'lib.py', 'off.txt'], snippets: { 2: { 2: 'lookup elsewhere' } },
      symbols: [
        ['lookup', '0:4481', '0:' + Array.from({ length: 1200 }, (_, i) => i + 1).join(',') + '|2:2'],
        ['lookup', '0:2', '0:110'],
        ['외부', '1:993', '0:4512'],
      ],
    };
  });
  const seed = { 'comments/offscreen': { fid, path: 'a.txt', side: 'n', line: 4481, code: lines[4480][3], body: '정의에 남긴 글', at: AT, done: false } };
  for (const device of [PHONE, DESKTOP]) {
    const { page, errors, close } = await open(file, { device, hash: `#${fid}-n10`, seed });
    t.after(close);
    page.setDefaultTimeout(4000);
    const press = (locator) => device === PHONE ? locator.tap() : locator.click();
    await page.locator('.diff.can-read').waitFor();
    await inView(page, fid + '-n10');
    assert.equal(await page.locator('#diff > .cc-thread').count(), 0);
    assert.equal(await page.locator(`#${fid}-n4481`).count(), 0);
    const diff = await page.locator('#diff').elementHandle();
    const name = page.locator(`#${fid}-n10 > .c`);
    const clickWord = (loc) => device === PHONE ? loc.tap({ position: { x: 12, y: 7 } }) : loc.click({ position: { x: 12, y: 7 } });
    await clickWord(name);
    await page.locator('#refs').waitFor();
    assert.match(await page.locator('.refs-head').textContent(), /정의 1, 사용 1201/);
    assert.ok(await page.locator('.refs-row').count() <= 40);
    assert.equal(await page.locator('.refs-row').first().getAttribute('href'), `#${fid}-n4481`);
    await page.locator('.refs-list').evaluate((list) => {
      for (let n = 0; n < 50 && list.querySelector('button'); n++) list.querySelector('button').click();
    });
    assert.equal(await page.locator('.refs-row').count(), 1202);
    assert.match(await page.locator('.refs-row.off').textContent(), /lookup elsewhere/);
    await press(page.locator('.refs-row').first());
    await settleFrame(page);
    assert.ok(await diff.evaluate((node) => node.isConnected), 'a same-file jump preserves the diff');
    await inView(page, fid + '-n4481');
    assert.equal(await page.locator('#refs').count(), 0);
    assert.match(await page.locator(`#${fid}-n4481 + .cc-thread`).textContent(), /정의에 남긴 글/);
    await page.evaluate((id) => { location.hash = id; }, fid + '-n4512');
    await inView(page, fid + '-n4512');
    await clickWord(page.locator(`#${fid}-n4512 > .c`));
    await press(page.locator('.refs-row').first());
    await settleFrame(page);
    await inView(page, ctx + '-n993');
    assert.equal(await page.locator('#rv-btn').count(), 0);
    await press(page.getByRole('button', { name: '‹ 뒤로' }));
    await inView(page, fid + '-n4512');
    for (const n of [300, 1100, 1750, 2500, 3500, 4100, 10, 4963]) {
      await page.evaluate((hash) => { location.hash = hash; }, `${fid}-n${n}`);
      await inView(page, `${fid}-n${n}`);
      await settleFrame(page);
      assert.ok(await page.locator('#diff .ln').count() < 400);
    }
    assert.equal(await page.locator('.ln.flash').count(), 1);
    assert.equal(await page.locator('#find-row').isVisible(), false);
    assert.equal(await page.locator('#pin-btn').isVisible(), false);
    await press(page.getByRole('button', { name: '줄바꿈', exact: true }));
    await page.evaluate((id) => { location.hash = id; }, fid + '-n11');
    await inView(page, fid + '-n11');
    await page.locator('#diff').evaluate((node) => { node.scrollLeft = 500; });
    for (const n of [601, 1234, 2400, 3200, 4000, 4950]) {
      await page.evaluate((id) => { location.hash = id; }, fid + '-n' + n);
      await inView(page, fid + '-n' + n);
      await settleFrame(page);
    }
    assert.equal(await page.locator(`#${fid}-n11`).count(), 0);
    assert.equal(await page.locator('#diff').evaluate((node) => node.scrollLeft), 500);
    assert.deepEqual(errors, []);
    await close();
  }
});

test('couch-review: code and navigation work before optional resources load, even with matching names on one line', async (t) => {
  const lines = Array.from({ length: 900 }, (_, i) => ['+', 0, i + 1, i === 1 ? 'lookup(lookup)' : `const value${i} = 1;`]);
  const { file, fid } = reviewPage(lines, 'slow-resources', (data) => {
    data.files[0].path = 'a.ts';
    data.refs = { paths: ['a.ts'], snippets: {}, symbols: [
      ['lookup', '0:599', '0:2'], ['lookup', '0:799', '0:2'], ['lookup', '0:3', '0:12'],
    ] };
  });
  const page = await browser.newPage(DESKTOP);
  t.after(() => page.close());
  page.setDefaultTimeout(4000);
  const pending = [];
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.route('**/*', (route) => {
    if (route.request().url().startsWith('file:')) return route.continue();
    pending.push(route);
  });
  await page.goto(pathToFileURL(file).href + '#' + fid, { waitUntil: 'commit' });
  const source = page.locator(`#${fid}-n2 .c`);
  await source.waitFor();
  await page.keyboard.press('Control+f');
  await page.locator('#find-q').fill('ook');
  await page.locator('#find-q').press('Enter');
  await source.locator('mark.cur').waitFor();
  assert.ok(pending.some((r) => r.request().resourceType() === 'script'));
  for (const route of pending) {
    if (route.request().resourceType() === 'script') {
      await route.fulfill({ contentType: 'application/javascript', body: 'window.hljs = { highlight: (s) => ({ value: "<span class=hljs-title>" + s + "</span>" }) };' });
    } else await route.abort();
  }
  await source.locator('.hljs-title mark.cur').click();
  assert.match(await page.locator('.refs-head').textContent(), /정의 2, 사용 1/);
  assert.deepEqual(await page.locator('.refs-row').evaluateAll((a) => a.map((link) => link.hash)), [599, 799, 2].map(n => `#${fid}-n${n}`));
  await page.locator('.refs-row').nth(1).click();
  await inView(page, fid + '-n799');
  assert.deepEqual(errors, []);
});

test('couch-review: search, collapsed blocks, pins, changes and split rows reach unmounted lines', async (t) => {
  const lines = Array.from({ length: 3200 }, (_, i) => {
    const n = i + 1;
    const code = n === 100 ? 'header' : n === 1100 ? '  uniqueMatch' : n > 100 && n < 1800 ? '  wrapped text '.repeat(8) : 'text';
    return [' ', n, n, code];
  });
  for (const n of [2400, 200]) lines.splice(n - 1, 1, ['-', n, 0, '  old'], ['+', 0, n, '  new']);
  const { file, fid } = reviewPage(lines, 'long-navigation');
  const { page, errors, close } = await open(file, { hash: `#${fid}-n100` });
  t.after(close);
  page.setDefaultTimeout(4000);
  const row = (n) => page.locator(`#${fid}-n${n}`);
  const button = (name) => page.getByRole('button', { name, exact: true });
  await page.locator('.diff.can-read').waitFor();
  await row(100).locator('.fd').click();
  assert.equal(await page.locator('#jump-count').textContent(), '–/1');
  await button('찾기').click();
  await page.locator('#find-q').fill('uniqueMatch');
  await page.locator('#find-q').press('Enter');
  await settleFrame(page);
  await inView(page, fid + '-n1100');
  assert.equal(await row(1100).locator('mark.cur').textContent(), 'uniqueMatch');
  await button('찾기 닫기').click();
  await row(1100).hover();
  await row(1100).locator('.bm').click();
  await page.waitForFunction((id) => window.stored()['marks/all']?.files[id]?.pin?.key === 'n1100', fid);
  await button('다음 변경').click();
  await inView(page, fid + '-n2400');
  await settleFrame(page);
  assert.equal(await page.locator('#jump-count').textContent(), '2/2');
  await button('좌우').click();
  const del = page.locator(`#${fid}-o2400`);
  assert.equal(await del.evaluate((r) => r.nextElementSibling.dataset.key), 'n2400');
  assert.equal((await del.boundingBox()).y, (await row(2400).boundingBox()).y);
  await button('전체').click();
  await page.locator('#pin-btn').click();
  await inView(page, fid + '-n1100');
  assert.equal(await row(1100).locator('.mirror').count(), 1);
  await button('이전 변경').click();
  await inView(page, fid + '-n200');
  await button('좌우').click();
  await button('지운 줄').click();
  assert.equal(await page.locator(`#${fid}-o200`).count(), 0);
  assert.ok(await row(200).evaluate((r) => r.classList.contains('delmark')));
  await page.locator('#diff .fold').first().click();
  assert.ok(await page.locator('#diff .ln').count() < 400);
  assert.deepEqual(errors, []);
});

test('couch-review: a late comment can reveal a compacted line and global search counts unmounted rows', async (t) => {
  const lines = Array.from({ length: 1800 }, (_, i) => i === 0 ? ['+', 0, 1, 'needle'] : [' ', i, i + 1, `needle ${i + 1}`]);
  const { file, fid } = reviewPage(lines, 'late-comment');
  const { page, close, errors } = await open(file, { hash: `#${fid}` });
  t.after(close);
  page.setDefaultTimeout(4000);
  await page.locator('.diff.can-read').waitFor();
  await page.getByRole('button', { name: '전체', exact: true }).click();
  assert.equal(await page.locator('#diff .fold').count(), 1);
  await page.evaluate(async (fid) => {
    const db = await window.claude.use('db');
    await db.collection('comments').add({ fid, path: 'a.txt', side: 'n', line: 1700, code: 'needle 1700', body: 'late', at: new Date().toISOString(), done: false });
  }, fid);
  await page.locator(`#${fid}-n1700 + .cc-thread`).waitFor();
  assert.equal(await page.locator('#diff > .cc-thread').count(), 0);
  await page.getByRole('link', { name: '파일 목록' }).click();
  await page.locator('#gfind-q').fill('needle');
  await page.locator('.ghit').first().waitFor();
  assert.equal(await page.locator('#gfind-count').textContent(), '1800줄 · 1파일');
  assert.equal(await page.locator('.ghit').count(), 500);
  await page.locator('.ghit').last().click();
  await inView(page, fid + '-n500');
  assert.equal(await page.locator(`#${fid}-n500 mark`).textContent(), 'needle');
  assert.deepEqual(errors, []);
});

const READ_LINES = [[' ', 1, 1, 'head'], ['-', 2, 0, 'old'], ['+', 0, 2, 'alpha'], ['+', 0, 3, ''], ['+', 0, 4, 'beta'], ['+', 0, 5, 'gamma'], [' ', 3, 6, 'tail'], ['+', 0, 7, 'far']];
const readRows = (page) => page.locator('#diff .ln.read').evaluateAll((rows) => rows.map((r) => r.dataset.key));
const allStored = (page) => page.evaluate(() => window.stored());

test('couch-review: a changed line is marked read from a check that only shows on hover', async () => {
  const { file, fid } = reviewPage(READ_LINES, 'reads-desktop');
  const { page, errors, close } = await open(file, { user: null, hash: `#${fid}` });
  await page.locator('.diff.can-read').waitFor();
  await page.mouse.move(0, 0);
  const row = (key) => page.locator(`#${fid}-${key}`);
  assert.equal(await page.locator('.rd:visible').count(), 0);
  assert.equal(await row('n1').locator('.rd').count(), 0, 'an unchanged line has no check');
  assert.equal(await row('n3').locator('.rd').count(), 0, 'a blank line has no check');

  await row('n2').hover();
  assert.equal(await page.locator('.rd:visible').count(), 1);
  await row('n2').locator('.rd').click();
  await row('o2').hover();
  await row('o2').locator('.rd').click();
  assert.deepEqual(await readRows(page), ['o2', 'n2', 'n3']);
  assert.equal(await page.locator('#rv-btn').textContent(), '확인 2/5');
  assert.equal(await page.locator('.cc-composer').count(), 0);
  await page.mouse.move(0, 0);
  assert.equal(await page.locator('.rd:visible').count(), 0, 'nothing but the dimming stays on a read line');

  for (const name of ['지운 줄', '좌우']) {
    await page.getByRole('button', { name, exact: true }).click();
    await row('n2').hover();
    const [bm, rd] = await Promise.all(['.bm', '.rd'].map((c) => row('n2').locator(c).boundingBox()));
    assert.ok(bm.x + bm.width <= rd.x + 0.5, `${name}: the check does not cover the bookmark`);
    assert.ok((await readRows(page)).includes('n2'));
  }
  await row('n2').locator('.rd').click();
  assert.deepEqual(await readRows(page), ['o2']);
  await page.waitForFunction((id) => window.stored()[`reads/${id}`].lines.length === 1, fid);
  assert.deepEqual(errors, []);
  await close();
});

test('couch-review: on a phone the check opens from the line number and walks down the change', async () => {
  const { file, fid } = reviewPage(READ_LINES, 'reads-phone');
  const { page, errors, close } = await open(file, { user: null, device: PHONE, hash: `#${fid}` });
  await page.locator('.diff.can-read').waitFor();
  const row = (key) => page.locator(`#${fid}-${key}`);
  assert.equal(await page.locator('.rd:visible').count(), 0);
  await row('n2').locator('.n').tap();
  for (const key of ['n2', 'n4', 'n5']) {
    assert.equal(await page.locator('.rd:visible').count(), 1);
    await row(key).locator('.rd').tap();
  }
  assert.equal(await page.locator('.rd:visible').count(), 0, 'it stops at the end of the change');
  assert.deepEqual(await readRows(page), ['n2', 'n3', 'n4', 'n5']);
  await row('n7').locator('.n').tap();
  await row('n1').locator('.c').first().tap();
  assert.equal(await page.locator('.rd:visible').count(), 0, 'tapping code puts the check away');
  assert.ok(await fits(page));
  assert.deepEqual(errors, []);
  await close();
});

const BLOCK_LINES = [
  [' ', 1, 1, 'function kept() {'], ['-', 2, 0, '  old();'], ['+', 0, 2, '  a();'], [' ', 3, 3, '  same();'], ['+', 0, 4, '  b();'], [' ', 4, 5, '}'],
  ['+', 0, 6, 'function added() {'], ['+', 0, 7, '  c();'], ['+', 0, 8, ''], ['+', 0, 9, '  d();'], ['+', 0, 10, '}'], ['+', 0, 11, 'last();'],
];
const center = async (locator) => { const b = await locator.boundingBox(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; };

test('couch-review: dragging the check marks the lines passed over and dragging from a read line clears them', async () => {
  const { file, fid } = reviewPage(BLOCK_LINES, 'reads-drag');
  const { page, errors, close } = await open(file, { user: null, hash: `#${fid}` });
  await page.locator('.diff.can-read').waitFor();
  const row = (key) => page.locator(`#${fid}-${key}`);
  const drag = async (from, to) => {
    await row(from).hover();
    const a = await center(row(from).locator('.rd'));
    const b = await center(row(to));
    await page.mouse.move(a.x, a.y);
    await page.mouse.down();
    await page.mouse.move(a.x, b.y, { steps: 6 });
    await page.mouse.up();
  };
  await drag('n2', 'n7');
  assert.deepEqual(await readRows(page), ['n2', 'n4', 'n6', 'n7', 'n8']);
  await drag('n7', 'n4');
  assert.deepEqual(await readRows(page), ['n2']);
  assert.equal(await page.locator('.rd-pick, .rd-from, .rd-dragging').count(), 0);
  await row('n2').hover();
  await row('n2').locator('.rd').click();
  assert.deepEqual(await readRows(page), [], 'a plain click still works after a drag');

  await page.getByRole('button', { name: '좌우', exact: true }).click();
  await drag('n2', 'n6');
  assert.deepEqual(await readRows(page), ['n2', 'n4', 'n6'], 'side by side keeps to the column it started in');
  assert.equal(await page.locator('.cc-composer').count(), 0);
  assert.deepEqual(errors, []);
  await close();
});

test('couch-review: the check of an unchanged or folded header covers its whole block', async () => {
  const { file, fid } = reviewPage(BLOCK_LINES, 'reads-block');
  const { page, errors, close } = await open(file, { user: null, hash: `#${fid}` });
  await page.locator('.diff.can-read').waitFor();
  const row = (key) => page.locator(`#${fid}-${key}`);
  const check = async (key) => { await row(key).hover(); await row(key).locator('.rd').click(); };
  await check('n1');
  assert.deepEqual(await readRows(page), ['o2', 'n2', 'n4']);
  await check('n1');
  assert.deepEqual(await readRows(page), []);

  await check('n6');
  assert.deepEqual(await readRows(page), ['n6'], 'an open changed header is one line');
  await row('n6').locator('.fd').click();
  await check('n6');
  assert.deepEqual(await readRows(page), ['n6', 'n7', 'n8', 'n9', 'n10']);

  await check('n1');
  await check('n1');
  await page.getByRole('button', { name: '지운 줄', exact: true }).click();
  await check('n1');
  await page.getByRole('button', { name: '지운 줄', exact: true }).click();
  assert.ok(!(await readRows(page)).includes('o2'), 'a hidden deleted line is not marked');
  assert.deepEqual(errors, []);
  await close();
});

test('couch-review: on a phone the check drags without scrolling the page and scrolls at the edge', async () => {
  const lines = Array.from({ length: 80 }, (_, i) => ['+', 0, i + 1, `line ${i + 1}`]);
  const { file, fid } = reviewPage(lines, 'reads-touch');
  const { page, errors, close } = await open(file, { user: null, device: PHONE, hash: `#${fid}` });
  await page.locator('.diff.can-read').waitFor();
  const row = (key) => page.locator(`#${fid}-${key}`);
  const cdp = await page.context().newCDPSession(page);
  const touch = (type, x, y) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x, y }] });
  await row('n2').locator('.n').tap();
  const a = await center(row('n2').locator('.rd'));
  const b = await center(row('n8'));
  const before = await page.evaluate(() => window.scrollY);
  await touch('touchStart', a.x, a.y);
  for (let k = 1; k <= 6; k++) await touch('touchMove', a.x, a.y + ((b.y - a.y) * k) / 6);
  await touch('touchEnd');
  assert.equal(await page.evaluate(() => window.scrollY), before);
  assert.deepEqual(await readRows(page), ['n2', 'n3', 'n4', 'n5', 'n6', 'n7', 'n8']);
  assert.equal(await row('n9').locator('.rd').isVisible(), true, 'the check moves on to the next line');

  const c = await center(row('n9').locator('.rd'));
  await touch('touchStart', c.x, c.y);
  await touch('touchMove', c.x, 600);
  await touch('touchMove', c.x, 630);
  await page.waitForFunction((y) => window.scrollY > y + 200, before);
  await touch('touchEnd');
  assert.ok((await readRows(page)).length > 30);
  assert.deepEqual(errors, []);
  await close();
});

test('couch-review: read lines follow their content after a republish and edited lines become unread', async () => {
  const { file, fid } = reviewPage(READ_LINES, 'reads-before');
  const first = await open(file, { user: null, hash: `#${fid}` });
  await first.page.locator('.diff.can-read').waitFor();
  for (const key of ['n2', 'n4', 'n5', 'n7']) {
    await first.page.locator(`#${fid}-${key}`).hover();
    await first.page.locator(`#${fid}-${key} .rd`).click();
  }
  await first.page.waitForFunction((id) => window.stored()[`reads/${id}`]?.lines.length === 4, fid);
  const seed = await allStored(first.page);
  await first.close();

  const moved = [[' ', 1, 1, 'top'], [' ', 2, 2, 'head'], ['+', 0, 3, 'alpha'], ['+', 0, 4, 'beta'], ['+', 0, 5, 'GAMMA'], [' ', 3, 6, 'tail'], ['+', 0, 7, 'far']];
  const next = await open(reviewPage(moved, 'reads-after').file, { user: null, seed, hash: `#${fid}` });
  await next.page.locator('.diff.can-read').waitFor();
  assert.deepEqual(await readRows(next.page), ['n3', 'n4', 'n7']);
  await next.close();
});

test('a rejected DB declaration leaves both pages readable and explains missing comments', async () => {
  for (const file of [reviewPage().file, reportFile('missing-db')]) {
    const opened = await open(file, { dbError: 'not_declared' });
    await opened.page.getByText(/댓글 DB가 선언되지 않았습니다/).waitFor({ timeout: 3000 });
    assert.ok((await opened.page.locator('main').innerText()).trim());
    assert.deepEqual(opened.errors, []);
    await opened.close();
  }
});

test('couch-review: a refused read mark is taken back and said so, and no storage shows no check', async () => {
  const { file, fid } = reviewPage(READ_LINES, 'reads-fail');
  const refused = await open(file, { user: null, hash: `#${fid}` });
  await refused.page.locator('.diff.can-read').waitFor();
  await refused.page.evaluate(() => { window.failWrites = true; });
  await refused.page.locator(`#${fid}-n2`).hover();
  await refused.page.locator(`#${fid}-n2 .rd`).click();
  await refused.page.getByText('읽은 줄을 저장하지 못했습니다').waitFor();
  assert.deepEqual(await readRows(refused.page), []);
  await refused.close();

  const offline = await open(file, { claude: false, hash: `#${fid}` });
  await offline.page.locator(`#${fid}-n2`).hover();
  assert.equal(await offline.page.locator('.rd:visible').count(), 0);
  await offline.close();
});

test('the copy button shows on hover, copies only the command and does not open the comment box', async () => {
  const report = perf((r) => {
    r.entities.push({ id: 'cmd', text: 'Copy-Item C:\\app\\a.yaml E:\\a.yaml', kind: 'command' });
    r.findings[0].items = ['백업 명령: {e:cmd}'];
  });
  for (const blocked of [false, true]) {
    const { page, errors, close } = await open(reportFile(`copy-${blocked}`, report));
    await page.locator('body.cc-on').waitFor();
    await page.evaluate((deny) => {
      Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => { if (deny) throw new Error('denied'); window.copied = text; } } });
      document.addEventListener('copy', () => { window.copied = document.activeElement.value; });
    }, blocked);
    const button = page.locator('pre .copy');
    assert.equal(await button.evaluate((n) => getComputedStyle(n).opacity), '0');
    await page.locator('pre').hover();
    assert.equal(await button.evaluate((n) => getComputedStyle(n).opacity), '1');
    await button.click();
    await page.getByRole('button', { name: '복사됨' }).waitFor();
    assert.equal(await button.textContent(), '');
    assert.equal(await button.locator('svg').count(), 1);
    await page.getByRole('button', { name: '복사', exact: true }).waitFor();
    assert.equal(await page.evaluate(() => window.copied), 'Copy-Item C:\\app\\a.yaml E:\\a.yaml');
    assert.equal(await page.locator('.cc-composer').count(), 0);
    assert.deepEqual(errors, []);
    await close();
  }
  const phone = await open(reportFile('copy-phone', report), { device: PHONE });
  assert.equal(await phone.page.locator('pre .copy').evaluate((n) => getComputedStyle(n).opacity), '1');
  assert.ok(await fits(phone.page));
  await phone.close();
});
