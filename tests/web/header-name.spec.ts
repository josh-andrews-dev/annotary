// A long Document Name on the one-row Document header (#112): the Name gives way with an ellipsis
// and keeps its full text in `title`; Compare, the status line, History and the Actions keep their
// row in every band of the wide header. The narrow header, the list's top bar and a site's header
// keep their own rules. Real data is `verify/scenarios/visual-refresh.spec.ts`.
import { test, expect, type Page } from '@playwright/test';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { REPO_ROOT, cli, harness, pushVersion, rangeOf, seedDoc } from './harness';
import { openDoc } from './actions';

const MD = `# Rollout plan

The two-tier cache is the proposal under review here.

A second paragraph that nobody has commented on yet.
`;

/** A decisions table: the header gains the Decisions pill, as a real Document often has. */
const DECISIONS = `
| Decision | Options | Recommended | Decided |
|---|---|---|---|
| D1 | A, B | A | |

## D1. Where the cache runs

- Recommended: A. The existing box.
- B. A new VM.
`;

/** Two Names well over 100 characters: words, and one unbroken word. */
const NAMES = {
  words:
    'Quarterly platform review notes and the follow ups we agreed on for the tile cache rollout across every region and its on call rota',
  unbroken:
    'quarterly_platform_review_notes_and_the_follow_ups_we_agreed_on_for_the_tile_cache_rollout_across_every_region_and_its_on_call_rota',
};

/** One width in each band of the wide header's CSS (`app.css`: 1100, 1366 and 1800 are its edges).
 *  `pill`: the row also holds the Decisions pill. At 1100 the controls with the pill take about
 *  1030 px of the 1100, leaving no room for a Name, so that header wraps its controls instead. */
const WIDTHS = [
  { width: 1100, band: 'small laptop (1100-1365)', pill: false },
  { width: 1366, band: 'laptop (1366-1799)', pill: true },
  { width: 1440, band: 'laptop (1366-1799)', pill: true },
  { width: 1800, band: 'wide (1800 and up)', pill: true },
  { width: 2200, band: 'wide (1800 and up)', pill: true },
];

/** A Document as busy as a real one: a second Version (Compare), an open Thread that mentions the
 *  viewer (the status line's longest form), the head's Action buttons and, with `decisions`, the
 *  Decisions pill. */
function seedBusy(name: string, decisions = false): string {
  const md = decisions ? MD + DECISIONS : MD;
  const d = seedDoc(name, md);
  pushVersion(d, md.replace('nobody', 'no one'), 'a small edit to make a second Version');
  cli(harness().agent, ['thread', 'new', d.id, rangeOf(MD, 'two-tier cache'), '-m', 'Is this settled, @rowan?']);
  return d.id;
}

/** The header's height and whether its controls share the Name's row. */
async function headerRow(page: Page) {
  return page.evaluate(() => {
    const hdr = document.querySelector('header.cd-hdr')!;
    const mid = (sel: string) => {
      const b = document.querySelector(sel)!.getBoundingClientRect();
      return b.top + b.height / 2;
    };
    const name = mid('#cd-line .cd-name');
    const offRow = ['#cd-compare', '.cd-rest > .cd-qopen', '.cd-rest > .cd-status', '#cd-whatsnew', '#cd-actbtns']
      .filter((sel) => document.querySelector(sel))
      .filter((sel) => Math.abs(mid(sel) - name) > 8);
    return { height: hdr.getBoundingClientRect().height, offRow };
  });
}

for (const [kind, name] of Object.entries(NAMES)) {
  // spec: S55-01
  test(`a long Name (${kind}) is cut on one header row in every wide band`, async ({ page }) => {
    expect(name.length).toBeGreaterThan(120);
    // the same Name, ending `-pill` / ` pill`, on a Document with a decisions table
    const pillName = name.slice(0, -4) + (kind === 'words' ? ' pill' : '_pill');
    const docs = { plain: { id: seedBusy(name), name }, pill: { id: seedBusy(pillName, true), name: pillName } };
    for (const { width, band, pill } of WIDTHS) {
      for (const which of pill ? (['plain', 'pill'] as const) : (['plain'] as const)) {
        const d = docs[which];
        const at = `${width} px, ${band}${which === 'pill' ? ', with the Decisions pill' : ''}`;
        await openDoc(page, d.id, { width });
        await expect(page.locator('#cd-actbtns .cd-actbtn').first()).toBeVisible();
        if (which === 'pill') await expect(page.locator('.cd-rest > .cd-qopen')).toBeVisible();
        const row = await headerRow(page);
        expect.soft(row.height, `${at}: the header wraps`).toBeLessThanOrEqual(60);
        expect.soft(row.offRow, `${at}: controls left the Name's row`).toEqual([]);
        const nm = page.locator('#cd-line .cd-name');
        await expect(nm).toHaveAttribute('title', d.name);
        const cut = await nm.evaluate((e) => ({
          cut: e.scrollWidth > e.clientWidth,
          ellipsis: getComputedStyle(e).textOverflow,
          width: e.getBoundingClientRect().width,
        }));
        expect.soft(cut.cut, `${at}: the Name is cut`).toBe(true);
        expect.soft(cut.ellipsis, at).toBe('ellipsis');
        expect.soft(cut.width, `${at}: the Name keeps some of its text`).toBeGreaterThanOrEqual(30);
      }
    }
  });
}

// spec: S55-02
test('below 850 px the header keeps its narrow one-line form with a long Name', async ({ page }) => {
  const id = seedBusy(NAMES.unbroken.replace('quarterly', 'narrow'));
  for (const width of [390, 600, 849]) {
    await openDoc(page, id, { width });
    const got = await page.evaluate(() => {
      const hdr = document.querySelector('header.cd-hdr')!;
      const nm = document.querySelector('#cd-line .cd-name')!;
      return {
        height: hdr.getBoundingClientRect().height,
        wrap: getComputedStyle(hdr).flexWrap,
        rest: getComputedStyle(document.querySelector('#cd-rest')!).display,
        arrows: getComputedStyle(document.querySelector('#cd-line .cd-arrows')!).display,
        cut: nm.scrollWidth > nm.clientWidth,
      };
    });
    expect(got, `${width} px`).toEqual({ height: 52, wrap: 'nowrap', rest: 'none', arrows: 'flex', cut: true });
  }
});

// spec: S55-03
test("the list's top bar keeps its wrap rules, and a site's header holds one row", async ({ page }) => {
  // The list: one row wide; below 850 px it wraps on purpose rather than collapsing to one line.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(harness().url + '/');
  const nav = page.locator('header.cd-hdr-nav');
  expect((await nav.boundingBox())!.height).toBeLessThanOrEqual(60);
  await page.setViewportSize({ width: 390, height: 844 });
  expect(await nav.evaluate((e) => getComputedStyle(e).flexWrap)).toBe('wrap');
  expect(await nav.locator('.cd-line').evaluate((e) => getComputedStyle(e).flexWrap)).toBe('wrap');

  // A site with a long Name: the workbench's header (`site.css`) stays one row at 1440.
  const siteName = 'site-' + NAMES.unbroken.slice(0, 120);
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'cd-web-site-'));
  fs.cpSync(path.join(REPO_ROOT, 'fixtures', 'sites', 'fieldnotes'), path.join(root, siteName), { recursive: true });
  const out = cli(harness().owner, ['push', `${siteName}/`, '--vault', 'web'], root);
  const m = new RegExp(`^${siteName}\\t(\\S+)\\tv1`, 'm').exec(out);
  if (!m) throw new Error('push did not print the id: ' + out);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${harness().url}/d/${m[1]}`);
  await page.waitForSelector('.cd-app.cd-sitepage.cd-ready');
  const hdr = await page.locator('.cd-sitepage > header.cd-hdr').boundingBox();
  expect(hdr!.height, "the site's header wraps").toBeLessThanOrEqual(60);
  await expect(page.locator('#cd-line .cd-name')).toHaveAttribute('title', siteName);
});

/** The header's parts (looking through `display: contents` wrappers and into the Name's line) whose
 *  boxes overlap another part's. */
async function overlaps(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const items: { name: string; r: DOMRect }[] = [];
    const walk = (el: Element) => {
      for (const c of Array.from(el.children)) {
        // the Name's line is looked into whatever its display: its parts must not overflow it
        if (getComputedStyle(c).display === 'contents' || c.id === 'cd-line' || c.classList.contains('cd-namebox')) walk(c);
        else {
          const r = c.getBoundingClientRect();
          if (r.width > 0 && r.height > 0) items.push({ name: c.id || c.className, r });
        }
      }
    };
    walk(document.querySelector('header.cd-hdr')!);
    const out: string[] = [];
    for (let i = 0; i < items.length; i++)
      for (let j = i + 1; j < items.length; j++) {
        const a = items[i].r, b = items[j].r;
        const x = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const y = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (x > 1 && y > 1) out.push(`${items[i].name} / ${items[j].name}`);
      }
    return out;
  });
}

const scrollsSideways = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);

/** Every wide band, its edges included: where the row's fixed parts do not all fit, they wrap. */
const ALL_WIDE = [850, 1000, 1100, 1194, 1366, 1440, 1800, 2200];

/** A Document in a Vault with a long name, deleted (the header gains `deleted` and Restore). */
function seedDeletedInLongVault(): string {
  const vault = 'engineering-design-reviews-and-decisions';
  cli(harness().owner, ['vault', 'create', vault]);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cd-web-doc-'));
  const name = 'deleted-' + NAMES.unbroken.slice(0, 100);
  fs.writeFileSync(path.join(dir, `${name}.md`), MD + DECISIONS);
  const out = cli(harness().owner, ['push', `${name}.md`, '--vault', vault], dir);
  const id = new RegExp(`^${name}\\t(\\S+)\\tv1`, 'm').exec(out)![1];
  cli(harness().owner, ['delete', id]);
  return id;
}

// spec: S55-04
test('the parts of a wide header never overlap: a long Vault, a deleted Document', async ({ page }) => {
  const id = seedDeletedInLongVault();
  for (const width of ALL_WIDE) {
    await openDoc(page, id, { width });
    await expect(page.locator('#cd-restore')).toBeVisible();
    expect.soft(await overlaps(page), `${width} px`).toEqual([]);
    expect.soft(await scrollsSideways(page), `${width} px: scrolls sideways`).toBe(false);
  }
});

test.describe('on an iPad', () => {
  test.use({
    userAgent:
      'Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1',
  });

  // spec: S55-04
  test('the "Open in Annotary" chip and a long Name never overlap the controls', async ({ page }) => {
    const id = seedBusy('ipad-' + NAMES.words.slice(0, 110), true);
    for (const width of ALL_WIDE) {
      await openDoc(page, id, { width });
      await expect(page.locator('#cd-openapp')).toBeVisible();
      expect.soft(await overlaps(page), `${width} px`).toEqual([]);
      expect.soft(await scrollsSideways(page), `${width} px: scrolls sideways`).toBe(false);
    }
  });
});
