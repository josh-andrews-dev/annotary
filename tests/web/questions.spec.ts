// Questions in a browser: the table's quiet pills and the Decision Cards the server drew in the
// first paint, answered with a click or the keyboard (optimistic, rolled back on failure), the live
// feed updating another viewer, Accept recommended, Other… with its note, Discuss in Thread, a
// mid-review Question's card, and the read-only, narrow and dark states. The embed path is in
// `embed.spec.ts`, a site's Decisions tab in `sites.spec.ts`; the server side in
// `crates/annotary/tests/questions_web.rs`.
import { test, expect, type Page } from '@playwright/test';
import { harness, cli, seedDoc, pushVersion } from './harness';
import { openDoc, waitLive } from './actions';

const MD = `# Launch plan

| Decision | Options | Recommended | Decided |
|---|---|---|---|
| D1 | A, B | A | |
| D2 | A, B, C | B | |

## D1. Where the service runs

- Recommended: A. The existing box — no new hardware to buy.
- B. A new VM.

## D2. Which region

- A. us-east
- B. eu-west
- C. us-west
`;

const pill = (page: Page, key: string) => page.locator(`.cd-qpill[data-q="${key}"]`);
const card = (page: Page, key: string) => page.locator(`#cd-dpanel .cd-dcard[data-q="${key}"]`);
const opt = (page: Page, key: string, o: string) => card(page, key).locator(`.cd-dopt[data-o="${o}"]`);
const answers = (id: string) => cli(harness().owner, ['show', id]).split('\n').find((l) => l.startsWith('questions:'));

// spec: S50-11, S54-01, S54-02
test('the table keeps its prose; its pill opens the card, a row answers, a failure rolls back', async ({ page }) => {
  const { id } = seedDoc('q-click', MD);
  await openDoc(page, id);
  // The prose is the Document's own: one quiet pill per Question, in its Decided cell.
  await expect(page.locator('.cd-qrow, .cd-qradio, .cd-qcell')).toHaveCount(0);
  await expect(page.locator('#cd-doc .cd-qx')).toHaveCount(2);
  await expect(pill(page, 'D1')).toHaveText('D1 · Needs answer →');
  await expect(page.locator('#cd-doc tbody tr').first().locator('td').last()).toContainText('D1 · Needs answer');
  await expect(page.locator('#cd-qopen')).toHaveText('Decisions 0/2');
  await expect(page.locator('#cd-dpanel')).toBeHidden();
  await pill(page, 'D1').click();
  await expect(page.locator('#cd-dpanel')).toBeVisible();
  await expect(page.locator('#cd-qopen')).toHaveAttribute('aria-expanded', 'true');
  // The card: title, state, full words and rationale, Recommended, Other….
  await expect(card(page, 'D1').locator('.cd-dtitle')).toHaveText('Where the service runs');
  await expect(card(page, 'D1').locator('.cd-dstate')).toHaveText('Needs answer');
  await expect(opt(page, 'D1', 'A')).toContainText('The existing box');
  await expect(opt(page, 'D1', 'A').locator('.cd-ddesc')).toHaveText('no new hardware to buy');
  await expect(opt(page, 'D1', 'A').locator('.cd-drec')).toHaveText('Recommended');
  await expect(opt(page, 'D1', 'other')).toContainText('Other…');
  const h = await opt(page, 'D1', 'B').evaluate((b) => b.getBoundingClientRect().height);
  expect(h).toBeGreaterThanOrEqual(44);
  await expect(opt(page, 'D1', 'A')).toBeFocused();
  // A click answers; the card, its voters, the pill and the counts follow.
  await opt(page, 'D1', 'B').click();
  await expect(opt(page, 'D1', 'B')).toHaveAttribute('aria-pressed', 'true');
  await expect(opt(page, 'D1', 'B').locator('.cd-dv')).toHaveText('@rowan');
  await expect(card(page, 'D1').locator('.cd-dstate')).toHaveText('Answered: B');
  await expect(pill(page, 'D1')).toHaveText('D1 · Answered: B →');
  await expect(page.locator('#cd-qsum')).toHaveText('1 of 2 answered');
  await expect(page.locator('#cd-qopen')).toHaveText('Decisions 1/2');
  await expect.poll(() => answers(id)).toBe('questions: D1=B D2=-');
  // The keyboard: a focused row answers on Space.
  await opt(page, 'D2', 'C').focus();
  await page.keyboard.press('Space');
  await expect.poll(() => answers(id)).toBe('questions: D1=B D2=C');
  // Pressed again: withdrawn.
  await opt(page, 'D2', 'C').click();
  await expect.poll(() => answers(id)).toBe('questions: D1=B D2=-');
  await expect(card(page, 'D2').locator('.cd-dstate')).toHaveText('Needs answer');
  // A refused answer goes back, with the error.
  await page.route('**/questions/D2/answer', (r) => r.fulfill({ status: 500, body: '{"error":"internal","message":"boom"}' }));
  await opt(page, 'D2', 'A').click();
  await expect(page.locator('#cd-toast')).toContainText('Answer to D2 not saved');
  await expect(opt(page, 'D2', 'A')).toHaveAttribute('aria-pressed', 'false');
  await expect(opt(page, 'D2', 'A').locator('.cd-dv')).toHaveCount(0);
  // The close button and Escape put the panel away.
  await page.locator('.cd-dclose').click();
  await expect(page.locator('#cd-dpanel')).toBeHidden();
  await page.locator('#cd-qopen').click();
  await opt(page, 'D1', 'A').focus();
  await page.keyboard.press('Escape');
  await expect(page.locator('#cd-dpanel')).toBeHidden();
});

// spec: S50-11, S54-02
test('Accept recommended answers every open one, by button or K; another viewer sees it live', async ({ page, browser }) => {
  const { id } = seedDoc('q-live', MD);
  const other = await browser.newPage();
  await other.setExtraHTTPHeaders({ Authorization: 'Bearer ' + harness().agent });
  await openDoc(other, id);
  await waitLive(other);
  await openDoc(page, id);
  await page.locator('#cd-qopen').click();
  await expect(page.locator('#cd-qaccept')).toHaveText('Accept recommended (2)');
  await page.locator('#cd-qaccept').click();
  await expect.poll(() => answers(id)).toBe('questions: D1=A D2=B');
  await expect(page.locator('#cd-qaccept')).toBeHidden();
  await expect(other.locator('.cd-qpill[data-q="D2"]')).toHaveText('D2 · Needs answer →');
  await other.locator('#cd-qopen').click();
  await expect(other.locator('#cd-dpanel .cd-dcard[data-q="D2"] .cd-dopt[data-o="B"] .cd-dv')).toHaveText('@rowan');
  await expect(other.locator('#cd-dpanel .cd-dcard[data-q="D2"] .cd-dopt[data-o="B"]')).toHaveAttribute('aria-pressed', 'false');
  // K in the panel: the agent accepts its own.
  await other.locator('#cd-dpanel .cd-dcard[data-q="D1"] .cd-dopt[data-o="B"]').focus();
  await other.keyboard.press('k');
  const voters = () => (JSON.parse(cli(harness().owner, ['show', id, '--json'])).questions as { answers: { by: string }[] }[])
    .map((q) => q.answers.map((a) => a.by).sort().join(','));
  await expect.poll(voters).toEqual(['rowan,scribe', 'rowan,scribe']);
  await other.close();
});

// spec: S50-11, S50-12
test('a newer Version pushed while the page is open closes its controls; an answer names the Version shown', async ({ page }) => {
  const doc = seedDoc('q-stale', MD);
  await openDoc(page, doc.id);
  await waitLive(page);
  await page.locator('#cd-qopen').click();
  await expect(page.locator('#cd-qaccept')).toBeVisible();
  pushVersion(doc, MD.replace('- B. A new VM.', '- B. A new VM, bigger.'), 'v2');
  await expect(page.locator('#cd-newver')).toBeVisible();
  await expect(opt(page, 'D1', 'B')).toBeDisabled();
  await expect(card(page, 'D1').locator('.cd-ddiscuss')).toBeDisabled();
  await expect(page.locator('#cd-qaccept')).toBeHidden();
  // Forced past the disabled state, the answer is for v1, which the server refuses.
  const sent = page.waitForRequest((r) => r.url().includes('/questions/D1/answer'));
  await opt(page, 'D1', 'B').evaluate((b: HTMLButtonElement) => { b.disabled = false; b.click(); });
  expect((await sent).postDataJSON()).toEqual({ option: 'B', version: 1 });
  await expect(page.locator('#cd-toast')).toContainText('Answer to D1 not saved');
  await expect(opt(page, 'D1', 'B')).toBeDisabled();
  expect(answers(doc.id)).toBe('questions: D1=- D2=-');
});

// spec: S50-09, S54-03
test('Other… keeps a note in the card for every viewer; Discuss in Thread opens the Thread only when asked', async ({ page, browser }) => {
  const { id } = seedDoc('q-other', MD);
  const other = await browser.newPage();
  await other.setExtraHTTPHeaders({ Authorization: 'Bearer ' + harness().agent });
  await openDoc(other, id);
  await waitLive(other);
  await openDoc(page, id);
  await pill(page, 'D1').click();
  await opt(page, 'D1', 'other').click();
  // Choosing Other… opens the note; nothing is sent and no Thread opens.
  const note = card(page, 'D1').locator('.cd-dnote textarea');
  await expect(note).toBeFocused();
  await expect(page.locator('.cd-composer')).toHaveCount(0);
  expect(answers(id)).toBe('questions: D1=- D2=-');
  await note.fill('Neither: a managed service.');
  await card(page, 'D1').locator('.cd-dsave').click();
  await expect.poll(() => answers(id)).toBe('questions: D1=other D2=-');
  await expect(card(page, 'D1').locator('.cd-dnote')).toBeHidden();
  await expect(card(page, 'D1').locator('.cd-dnotes li')).toHaveText('@rowan Neither: a managed service.');
  await expect(card(page, 'D1').locator('.cd-dstate')).toHaveText('Answered: Other');
  const q = JSON.parse(cli(harness().owner, ['show', id, '--json']));
  expect(q.questions[0].answers[0].note).toBe('Neither: a managed service.');
  // Another viewer sees the note live.
  await other.locator('#cd-qopen').click();
  await expect(other.locator('#cd-dpanel .cd-dcard[data-q="D1"] .cd-dnotes li')).toHaveText('@rowan Neither: a managed service.');
  await other.close();
  // Opened again, the note holds what was saved; ⌘↩ saves the edit.
  await opt(page, 'D1', 'other').click();
  await expect(note).toHaveValue('Neither: a managed service.');
  await note.fill('A managed service, after all.');
  await page.keyboard.press('Control+Enter');
  await expect(card(page, 'D1').locator('.cd-dnotes li')).toHaveText('@rowan A managed service, after all.');
  // Discuss in Thread: the Question's first Comment, at its place.
  await expect(page.locator('.cd-thread')).toHaveCount(0);
  await card(page, 'D1').locator('.cd-ddiscuss').click();
  await expect(page.locator('#cd-dpanel')).toBeHidden();
  const composer = page.locator('.cd-composer');
  await expect(composer).toBeVisible();
  await composer.locator('textarea').fill('Why not the box?');
  await page.keyboard.press('Control+Enter');
  const t1 = page.locator('.cd-thread[data-t="t1"]');
  await expect(t1.locator('.cd-qans')).toContainText('Other @rowan');
  expect(cli(harness().owner, ['thread', 'show', id, 't1'])).toContain('question: D1');
  // Again: a reply on that Thread, no second one.
  await page.locator('#cd-qopen').click();
  await card(page, 'D1').locator('.cd-ddiscuss').click();
  await expect(t1.locator('.cd-editor-reply')).toBeVisible();
});

// spec: S50-12
test('a mid-review Question is answered from its card', async ({ page }) => {
  const { id } = seedDoc('q-ask', '# Plan\n\nWe ship on Friday.\n');
  cli(harness().agent, ['thread', 'new', id, '--document', '-m', 'Ship on Friday?', '--ask', 'Yes', '--ask', 'Wait a week']);
  await openDoc(page, id);
  const t = page.locator('.cd-thread[data-t="t1"]');
  await t.click();
  await t.locator('.cd-qopt[data-o="B"]').click();
  await expect(t.locator('.cd-qwho')).toHaveText('Wait a week @rowan');
  await expect(t.locator('.cd-qopt[data-o="B"]')).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(() => answers(id)).toBe('questions: t1=B');
  // No table, so no panel and no pill.
  await expect(page.locator('#cd-dpanel, #cd-qopen, .cd-qpill')).toHaveCount(0);
});

for (const [scheme, width] of [['light', 1280], ['dark', 1280], ['light', 600], ['dark', 390]] as const) {
  // spec: S50-12, S54-02
  test(`${width} px and ${scheme}: the cards fit; an older Version is read-only; decided is closed; Compare has none`, async ({ page }) => {
    const doc = seedDoc(`q-states-${scheme}-${width}`, MD);
    cli(harness().owner, ['answer', doc.id, 'D1', 'B']);
    await page.emulateMedia({ colorScheme: scheme });
    await openDoc(page, doc.id, { width });
    await pill(page, 'D1').click();
    await expect(card(page, 'D1')).toBeVisible();
    const fits = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);
    expect(fits).toBe(true);
    const box = await page.locator('#cd-dpanel').boundingBox();
    expect(box!.x + box!.width).toBeLessThanOrEqual(width + 1);
    // Chosen is more than a color: the mark draws a check, the state says it in words.
    const check = (o: string) => opt(page, 'D1', o).locator('.cd-dmark').evaluate((m) => getComputedStyle(m, '::after').content);
    expect(await check('B')).not.toBe('none');
    expect(await check('A')).toBe('none');
    await expect(card(page, 'D1').locator('.cd-dstate')).toHaveText('Answered: B');
    pushVersion(doc, MD.replace('| D1 | A, B | A | |', '| D1 | A, B | A | B (@rowan) |'), 'record');
    await openDoc(page, doc.id, { v: 1, width });
    // Below 850 px the header's Decisions pill is in its overlay; the table's pill is always there.
    await pill(page, 'D1').click();
    await expect(opt(page, 'D1', 'B')).toBeDisabled();
    await expect(opt(page, 'D1', 'B')).toHaveAttribute('aria-pressed', 'true');
    // The head: D1 decided, its card closed and saying so; opened, its rows are read-only.
    await openDoc(page, doc.id, { width });
    await expect(pill(page, 'D1')).toHaveText('D1 · Decided: B →');
    await pill(page, 'D1').click();
    await expect(card(page, 'D1').locator('.cd-dstate')).toHaveText('Decided: B');
    await expect(card(page, 'D1')).toHaveAttribute('open', '');
    await expect(opt(page, 'D1', 'A')).toBeDisabled();
    await page.goto(`${harness().url}/d/${doc.id}/diff?from=1&to=2`);
    await expect(page.locator('.cd-qx, #cd-dpanel')).toHaveCount(0);
  });
}

const DECIDED = MD.replace('| D1 | A, B | A | |', '| D1 | A, B | A | B (@rowan, 2026-11-20) |')
  .replace('| D2 | A, B, C | B | |', '| D2 | A, B, C | B | C (@rowan, 2026-11-20) |');

/** What a reader takes away from `#cd-doc`: everything selected and copied (no whitespace). */
const copiedText = (page: Page) =>
  page.evaluate(() => {
    const s = window.getSelection()!;
    s.selectAllChildren(document.getElementById('cd-doc')!);
    const t = s.toString().replace(/\s+/g, '');
    s.removeAllRanges();
    return t;
  });

// spec: S50-16
test('a Version with Questions reads back as its Compare page: the controls are not the Document\'s text', async ({ page }) => {
  const doc = seedDoc('q-compare-text', MD);
  pushVersion(doc, DECIDED, 'record');
  await openDoc(page, doc.id);
  await expect(pill(page, 'D1')).toHaveText('D1 · Decided: B →');
  // The convention every Document-text reader follows: `#cd-doc` without strips and Question chrome.
  const docText = await page.locator('#cd-doc').evaluate((root) => {
    const c = root.cloneNode(true) as HTMLElement;
    c.querySelectorAll('.cd-strip, .cd-qx').forEach((e) => e.remove());
    return (c.textContent || '').replace(/\s+/g, '');
  });
  expect(docText).not.toContain('Decided:');
  // Selected and copied, the page gives the same text: the decided lines are not in it.
  expect(await copiedText(page)).toBe(docText);
  await page.goto(`${harness().url}/d/${doc.id}/diff?from=1&to=2`);
  await page.waitForSelector('.cd-app.cd-diffpage.cd-ready');
  const newer = await page.locator('#cd-dxdoc').evaluate((root) => {
    const c = root.cloneNode(true) as HTMLElement;
    c.querySelectorAll('del.cd-del, .cd-dx-del, .cd-sr, .cd-dx-sum, #cd-dxnote').forEach((e) => e.remove());
    return (c.textContent || '').replace(/\s+/g, '');
  });
  expect(newer).toBe(docText);
  // An open Question's buttons are not copied either.
  const open = seedDoc('q-copy-open', MD);
  await openDoc(page, open.id);
  const copied = await copiedText(page);
  expect(copied).not.toContain('Needsanswer');
  expect(copied).not.toContain('Other…');
});

for (const [state, width] of [['open', 1280], ['decided', 1280], ['open', 390]] as const) {
  // spec: S50-16
  test(`a selection across a Question's controls (${state}, ${width} px) maps to the source it covers`, async ({ page }) => {
    const md = state === 'open' ? MD : DECIDED;
    const doc = seedDoc(`q-select-${state}-${width}`, md);
    await openDoc(page, doc.id, { width });
    await expect(pill(page, 'D1')).toBeVisible();
    // From the place heading into the Option (no Question chrome is spliced between them).
    await page.evaluate(() => {
      const textIn = (sel: string, t: string) => {
        const w = document.createTreeWalker(document.querySelector(sel)!, NodeFilter.SHOW_TEXT);
        for (let n = w.nextNode(); n; n = w.nextNode()) {
          const k = (n.nodeValue || '').indexOf(t);
          if (k >= 0 && !n.parentElement!.closest('.cd-qx')) return { n, k };
        }
        throw new Error(`"${t}" not in ${sel}`);
      };
      const a = textIn('#cd-doc h2', 'Where the service runs');
      const b = textIn('#cd-doc li', 'The existing box');
      const r = document.createRange();
      r.setStart(a.n, a.k);
      r.setEnd(b.n, b.k + 'The existing box'.length);
      const s = window.getSelection()!;
      s.removeAllRanges();
      s.addRange(r);
    });
    const comment = page.locator('#cd-pill');
    await expect(comment).toBeVisible();
    await comment.click();
    const exact = 'Where the service runs\n\n- Recommended: A. The existing box';
    const quote = page.locator('.cd-composer .cd-quote q');
    await expect(quote).toContainText('Where the service runs');
    await expect(quote).not.toContainText('decided');
    await expect(quote).not.toContainText('Other');
    const ta = page.locator('.cd-composer textarea');
    await ta.fill('Across the controls.');
    await page.keyboard.press('Control+Enter');
    await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toBeVisible();
    const t1 = JSON.parse(cli(harness().owner, ['thread', 'show', doc.id, 't1', '--json']))[0];
    const lines = md.split('\n');
    const l0 = lines.findIndex((l) => l.includes('Where the service runs'));
    const l1 = lines.findIndex((l) => l.includes('The existing box'));
    const c0 = lines[l0].indexOf('Where');
    const c1 = lines[l1].indexOf('The existing box') + 'The existing box'.length;
    expect(t1.anchor.original.range).toBe(`${l0 + 1}:${c0}-${l1 + 1}:${c1}`);
    expect(t1.anchor.original.exact).toBe(exact);
  });
}

/** Selects from the start of the first text node under `from` to the end of `to`'s text `t`. */
const selectFrom = (page: Page, from: string, to: string, t: string) =>
  page.evaluate(([from, to, t]) => {
    const first = document.createTreeWalker(document.querySelector(from)!, NodeFilter.SHOW_TEXT).nextNode()!;
    const w = document.createTreeWalker(document.querySelector(to)!, NodeFilter.SHOW_TEXT);
    let n = w.nextNode();
    while (n && (n.nodeValue || '').indexOf(t) < 0) n = w.nextNode();
    const r = document.createRange();
    r.setStart(first, 0);
    r.setEnd(n!, (n!.nodeValue || '').indexOf(t) + t.length);
    const s = window.getSelection()!;
    s.removeAllRanges();
    s.addRange(r);
  }, [from, to, t]);

// spec: S50-16
test('a selection that starts in a Question\'s pill maps from the Document text after it', async ({ page }) => {
  const doc = seedDoc('q-start-pill', MD);
  await openDoc(page, doc.id);
  await expect(pill(page, 'D1')).toBeVisible();
  await selectFrom(page, '.cd-qpill[data-q="D1"]', '#cd-doc tbody tr:nth-child(2) td', 'D2');
  await expect(page.locator('#cd-pill')).toBeVisible();
  await page.locator('#cd-pill').click();
  await expect(page.locator('.cd-composer .cd-quote q')).toHaveText('D2');
  await expect(page.locator('#cd-toast')).not.toContainText('Could not map');
});

// spec: S50-16
test('a selection wholly inside a Question\'s controls offers no comment', async ({ page }) => {
  const doc = seedDoc('q-inside', MD);
  await openDoc(page, doc.id);
  await expect(pill(page, 'D1')).toBeVisible();
  for (const sel of ['.cd-qpill[data-q="D1"]', '.cd-qpill[data-q="D2"]']) {
    // Document text first, so the pill is up and the Question's selection has to take it down.
    await selectFrom(page, '#cd-doc h2', '#cd-doc h2', 'Where the service runs');
    await expect(page.locator('#cd-pill')).toBeVisible();
    await page.evaluate((sel) => {
      const r = document.createRange();
      r.selectNodeContents(document.querySelector(sel)!);
      const s = window.getSelection()!;
      s.removeAllRanges();
      s.addRange(r);
    }, sel);
    await expect(page.locator('#cd-pill')).toBeHidden();
  }
});

// spec: S50-12
test('a read-only page answers nothing, even with k in the panel', async ({ page }) => {
  const doc = seedDoc('q-ro-k', MD);
  pushVersion(doc, MD.replace('- B. A new VM.', '- B. A new VM, bigger.'), 'v2');
  await openDoc(page, doc.id, { v: 1 });
  let sent = 0;
  page.on('request', (r) => { if (r.url().includes('/answer')) sent++; });
  await pill(page, 'D1').click();
  await page.locator('#cd-dpanel').focus();
  await page.keyboard.press('k');
  await page.waitForTimeout(300);
  expect(sent).toBe(0);
  await expect(opt(page, 'D1', 'A')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.locator('#cd-dpanel')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('#cd-dpanel')).toBeHidden();
});
