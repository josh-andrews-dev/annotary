// Pushed content stays off the app origin, on the real data (S56-01, S56-02, S56-03, S56-05):
// every Markdown Document's head is served as the server's own render (and the scenario counts the
// stored renders that were replaced on first read), every real Asset carries `nosniff` and, unless
// it is video, audio or PDF, the sandbox policy, no site file is served at `/a/`, a loopback request
// naming another host is not signed in, and the Document pages still finish loading.
import * as http from 'node:http';
import { test } from '@playwright/test';
import { URL, cliJson, documents, expect, openDoc } from '../lib';

const ASSET_CSP = "sandbox; default-src 'none'; style-src 'unsafe-inline'";
const SITE_ENTRY_TYPE = 'text/html';

function rawGet(path: string, host: string): Promise<{ status: number; cookie: boolean }> {
  const u = new globalThis.URL(URL);
  return new Promise((resolve, reject) => {
    const req = http.request(
      { host: u.hostname, port: u.port, path, headers: { Host: host, Accept: 'text/html' } },
      (res) => {
        res.resume();
        resolve({ status: res.statusCode ?? 0, cookie: (res.headers['set-cookie'] ?? []).length > 0 });
      },
    );
    req.on('error', reject);
    req.end();
  });
}

test('renders, Assets, loopback names and page scripts on the real data', async ({ page }) => {
  test.setTimeout(600_000);
  const token = cliJson<{ token: string }>(['token', 'mint', '--name', 'verify-pushed-content']).token;
  const auth = { Authorization: `Bearer ${token}` };
  const api = async (path: string) => {
    const r = await fetch(`${URL}${path}`, { headers: auth });
    expect(r.status, path).toBe(200);
    return r;
  };

  const docs: any[] = [];
  for (const d of documents()) docs.push(await (await api(`/api/v1/docs/${d.id}`)).json());
  const markdown = docs.filter((d) => d.kind !== 'site');
  const sites = docs.filter((d) => d.kind === 'site');
  let replaced = 0;
  let assets = 0;
  let sandboxed = 0;
  const seen = new Set<string>();
  for (const d of markdown) {
    const n = d.version;
    const before = await (await api(`/api/v1/docs/${d.id}/versions/${n}`)).json();
    const html = await api(`/api/v1/docs/${d.id}/versions/${n}/html`);
    const renderer = html.headers.get('x-annotary-renderer');
    await html.arrayBuffer();
    const after = await (await api(`/api/v1/docs/${d.id}/versions/${n}`)).json();
    expect(after.renderer, d.id).toBe(renderer);
    if (before.html_hash !== after.html_hash || before.renderer !== after.renderer) replaced++;

    for (const a of before.manifest ?? []) {
      if (!a.hash || a.missing || seen.has(a.hash)) continue;
      seen.add(a.hash);
      const r = await fetch(`${URL}/a/${a.hash}`, { headers: auth });
      await r.arrayBuffer();
      expect(r.status, `${d.id} ${a.ref}`).toBe(200);
      expect(r.headers.get('x-content-type-options'), a.ref).toBe('nosniff');
      const type = r.headers.get('content-type') ?? '';
      expect(type, a.ref).not.toContain('html');
      const media = /^(video|audio)\/|^application\/pdf/.test(type);
      if (!media) {
        expect(r.headers.get('content-security-policy'), a.ref).toBe(ASSET_CSP);
        sandboxed++;
      }
      assets++;
    }
  }

  let siteFiles = 0;
  for (const d of sites.slice(0, 10)) {
    const v = await (await api(`/api/v1/docs/${d.id}/versions/${d.version}`)).json();
    const entry = (v.manifest ?? []).find((e: any) => e.type === SITE_ENTRY_TYPE && e.hash);
    if (!entry) continue;
    const r = await fetch(`${URL}/a/${entry.hash}`, { headers: auth });
    await r.arrayBuffer();
    expect(r.status, `${d.id} ${entry.ref}`).toBe(404);
    siteFiles++;
  }

  const port = new globalThis.URL(URL).port;
  const own = await rawGet('/', `127.0.0.1:${port}`);
  expect(own.status).toBe(200);
  const other = await rawGet('/', `rebind.example:${port}`);
  expect(other.status).toBe(303);
  expect(other.cookie).toBe(false);

  let loaded = 0;
  for (const d of markdown.slice(0, 15)) {
    await openDoc(page, d.id);
    const data = await page.evaluate(() => JSON.parse(document.getElementById('cd-data')!.textContent!).id);
    expect(data).toBe(d.id);
    loaded++;
  }

  const summary =
    `${markdown.length} Markdown Documents, ${replaced} stored head renders replaced by the server's; ` +
    `${assets} Assets (${sandboxed} sandboxed); ${siteFiles} site entry files refused at /a/; ` +
    `${loaded} Document pages loaded`;
  test.info().annotations.push({ type: 'data', description: summary });
  console.log(`pushed-content data: ${summary}`);
});
