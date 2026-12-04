/* annotary site bridge, protocol 1. Served after site_shim.js at /s/{token}/_annotary/bridge.js
   into every page of a reviewed site (`?review=1`). It talks only to window.parent, the review
   page on another origin, and only with {type:'cd-site-…', v:1} messages that carry page
   content. Comment mode turns clicks and selections into pins; interact mode leaves the page
   alone. Its overlay is one host element with a closed shadow root that never takes a click. */
(function () {
  'use strict';
  if (window.__annotarySite || window.parent === window) return;

  const V = 1;
  const TYPES = ['cd-site-hello', 'cd-site-set-mode', 'cd-site-show-pins', 'cd-site-scroll-to', 'cd-site-clear-pins'];
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'ANNOTARY-OVERLAY']);
  const BLOCKED_TEXT = 'External links are disabled during review.';

  // The /s/{token}/ prefix: the script's path up to `_annotary/`.
  const script = document.currentScript ||
    Array.from(document.scripts).find((s) => (s.src || '').includes('/_annotary/bridge.js'));
  const prefix = (() => {
    try {
      const p = new URL(script.src, location.href).pathname;
      const i = p.indexOf('/_annotary/');
      if (i >= 0) return p.slice(0, i + 1);
    } catch (_) { /* no script src: fall back to the URL shape */ }
    const m = /^\/s\/[^/]+\//.exec(location.pathname);
    return m ? m[0] : '/';
  })();

  let currentHref = location.href;
  const pathOf = (href) => {
    const p = new URL(href, location.href).pathname;
    if (!p.startsWith(prefix)) return '';
    try { return decodeURIComponent(p.slice(prefix.length)); } catch (_) { return p.slice(prefix.length); }
  };
  const page = () => ({ path: pathOf(currentHref), route: new URL(currentHref).hash || '', title: document.title || '' });
  const post = (type, body) => {
    try { window.parent.postMessage(Object.assign({ type, v: V }, body), '*'); } catch (_) { /* parent gone */ }
  };

  const collapse = (s) => String(s || '').replace(/\s+/g, ' ');
  const clip = (s, n) => (s.length > n ? s.slice(0, n) : s);
  const intOf = (n) => Math.round(Number(n) || 0);

  // ---- overlay: positioned in document coordinates, pointer-events:none throughout ----
  let host = null;
  let root = null;
  let hoverBox = null;
  let toastEl = null;
  function overlay() {
    if (host) return root;
    host = document.createElement('annotary-overlay');
    host.setAttribute('style', 'all:initial;position:absolute;top:0;left:0;width:0;height:0;' +
      'display:block;overflow:visible;z-index:2147483647;pointer-events:none;');
    root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = '<style>' +
      '*{box-sizing:border-box;pointer-events:none;font:600 12px/1.2 system-ui,-apple-system,sans-serif}' +
      '.box{position:absolute;border:2px solid #2f6fdf;background:rgba(47,111,223,.08);border-radius:3px;display:none}' +
      '.flash{position:absolute;border:2px solid #e0a100;background:rgba(224,161,0,.15);border-radius:3px;' +
      'animation:f 1.4s ease-out forwards}@keyframes f{0%,60%{opacity:1}100%{opacity:0}}' +
      '.pin{position:absolute;min-width:22px;height:22px;padding:0 6px;border-radius:11px;background:#2f6fdf;' +
      'color:#fff;display:flex;align-items:center;justify-content:center;transform:translate(-40%,-60%);' +
      'box-shadow:0 1px 3px rgba(0,0,0,.35)}' +
      '.toast{position:absolute;width:max-content;max-width:320px;padding:8px 12px;border-radius:6px;background:#222;color:#fff;' +
      'font-weight:500;display:none;box-shadow:0 2px 8px rgba(0,0,0,.3)}</style>' +
      '<div class="box"></div><div class="pins"></div><div class="toast" role="status"></div>';
    hoverBox = root.querySelector('.box');
    toastEl = root.querySelector('.toast');
    document.documentElement.appendChild(host);
    return root;
  }
  // An element's box in the overlay's coordinates (the host may sit under a positioned <html>).
  function boxOf(el) {
    const r = el.getBoundingClientRect();
    const o = host.getBoundingClientRect();
    return { x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height };
  }
  function place(node, b) {
    node.style.left = b.x + 'px'; node.style.top = b.y + 'px';
    node.style.width = b.w + 'px'; node.style.height = b.h + 'px';
  }
  let toastTimer = 0;
  function toast(text) {
    overlay();
    const o = host.getBoundingClientRect();
    toastEl.textContent = text;
    toastEl.style.left = (12 - o.left) + 'px';
    toastEl.style.top = (12 - o.top) + 'px';
    toastEl.style.display = 'block';
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { toastEl.style.display = 'none'; }, 2600);
  }
  function flash(el) {
    overlay();
    const f = document.createElement('div');
    f.className = 'flash';
    place(f, boxOf(el));
    root.appendChild(f);
    setTimeout(() => f.remove(), 1500);
  }
  const isOverlay = (t) => !!host && (t === host || (t instanceof Node && host.contains(t)));

  // ---- text: the page's visible text nodes, for quotes and their context ----
  function textNodes(range) {
    const out = [];
    const body = document.body || document.documentElement;
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT, {
      acceptNode(n) {
        for (let p = n.parentNode; p && p !== body; p = p.parentNode) {
          if (SKIP.has(p.nodeName)) return NodeFilter.FILTER_REJECT;
        }
        return !range || range.intersectsNode(n) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
      },
    });
    for (let n = walker.nextNode(); n; n = walker.nextNode()) out.push(n);
    return out;
  }
  function rangeText(range) {
    return textNodes(range).map((n) => {
      let s = n.data;
      if (n === range.endContainer) s = s.slice(0, range.endOffset);
      if (n === range.startContainer) s = s.slice(range.startOffset);
      return s;
    }).join('');
  }
  // W3C TextQuoteSelector: the exact text and up to 32 characters either side of it.
  function quoteOf(range, exactRaw) {
    const body = document.body || document.documentElement;
    const before = document.createRange();
    before.setStart(body, 0); before.setEnd(range.startContainer, range.startOffset);
    const after = document.createRange();
    after.setStart(range.endContainer, range.endOffset); after.setEnd(body, body.childNodes.length);
    const exact = clip(collapse(exactRaw).trim(), 2000);
    return {
      exact,
      prefix: collapse(rangeText(before)).trimStart().slice(-32),
      suffix: collapse(rangeText(after)).trimEnd().slice(0, 32),
    };
  }

  // ---- selectors: a unique, stable-looking id, else a :nth-of-type chain ----
  const AUTO_ID = /^(?:[a-f0-9-]{8,}|.*\d{4,}.*|(?:ember|react|radix|headlessui|mui|rc|r)[-_:]?\d.*|:.*)$/i;
  function goodId(el) {
    const id = el.id;
    if (!id || AUTO_ID.test(id)) return null;
    const sel = '#' + CSS.escape(id);
    try { return document.querySelectorAll(sel).length === 1 ? sel : null; } catch (_) { return null; }
  }
  function selectorOf(el) {
    const parts = [];
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
      const id = goodId(n);
      if (id) { parts.unshift(id); break; }
      const tag = n.localName;
      if (tag === 'body' || tag === 'html') { parts.unshift(tag); break; }
      let i = 1;
      for (let s = n.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === tag) i++;
      parts.unshift(tag + ':nth-of-type(' + i + ')');
    }
    while (parts.length > 1 && parts.join(' > ').length > 1024) parts.shift();
    return clip(parts.join(' > '), 1024);
  }

  function pinFor(el, range, exactRaw, pointX, pointY) {
    const r = el.getBoundingClientRect();
    const per = (v, start, size) => (size > 0 ? Math.max(0, Math.min(1000, Math.round(((v - start) / size) * 1000))) : 0);
    const p = page();
    return {
      path: p.path,
      route: p.route,
      selector: selectorOf(el),
      tag_name: el.localName,
      text: clip(collapse(el.innerText !== undefined ? el.innerText : el.textContent).trim(), 400),
      point: { x: per(pointX, r.left, r.width), y: per(pointY, r.top, r.height) },
      quote: quoteOf(range, exactRaw),
      rect: { x: intOf(r.left + window.scrollX), y: intOf(r.top + window.scrollY), w: intOf(r.width), h: intOf(r.height) },
    };
  }

  // ---- resolving a pin the parent sends back ----
  function byQuote(quote) {
    const exact = collapse(quote && quote.exact).trim();
    if (!exact) return null;
    const head = exact.slice(0, 24);
    for (const n of textNodes(null)) {
      if (!collapse(n.data).includes(head)) continue;
      for (let el = n.parentElement; el; el = el.parentElement) {
        if (collapse(el.textContent).includes(exact.slice(0, 200))) return el;
        if (el === document.body) break;
      }
    }
    return null;
  }
  function resolve(spec) {
    let el = null;
    if (spec && typeof spec.selector === 'string' && spec.selector) {
      try { el = document.querySelector(spec.selector); } catch (_) { el = null; }
    }
    const exact = collapse(spec && spec.quote && spec.quote.exact).trim();
    if (el && exact && !collapse(el.textContent).includes(exact.slice(0, 200))) return byQuote(spec.quote) || el;
    return el || byQuote(spec && spec.quote);
  }

  let shown = [];
  function drawPins() {
    if (!host) return;
    const layer = root.querySelector('.pins');
    layer.textContent = '';
    for (const { el, label } of shown) {
      if (!el.isConnected) continue;
      const b = boxOf(el);
      const m = document.createElement('div');
      m.className = 'pin';
      m.textContent = label;
      m.style.left = b.x + 'px'; m.style.top = b.y + 'px';
      layer.appendChild(m);
    }
  }

  // ---- mode, hover, pins ----
  let mode = 'interact';
  function setMode(next) {
    if (next !== 'interact' && next !== 'comment') return;
    mode = next;
    if (mode === 'interact' && hoverBox) hoverBox.style.display = 'none';
    post('cd-site-mode', { mode });
  }
  let hoverRaf = 0;
  let hoverTarget = null;
  document.addEventListener('mousemove', (e) => {
    if (mode !== 'comment' || isOverlay(e.target) || !(e.target instanceof Element)) return;
    hoverTarget = e.target;
    if (hoverRaf) return;
    hoverRaf = requestAnimationFrame(() => {
      hoverRaf = 0;
      if (mode !== 'comment' || !hoverTarget) return;
      overlay();
      place(hoverBox, boxOf(hoverTarget));
      hoverBox.style.display = 'block';
    });
  }, true);

  document.documentElement.addEventListener('mouseleave', () => {
    if (hoverBox) hoverBox.style.display = 'none';
  });

  let selectionPinned = false;
  document.addEventListener('mouseup', (e) => {
    selectionPinned = false;
    if (mode !== 'comment' || isOverlay(e.target)) return;
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !sel.rangeCount) return;
    const range = sel.getRangeAt(0);
    const text = collapse(sel.toString()).trim();
    if (!text) return;
    let el = range.commonAncestorContainer;
    if (el.nodeType !== 1) el = el.parentElement;
    if (!el || isOverlay(el)) return;
    selectionPinned = true;
    post('cd-site-selection', { pin: pinFor(el, range, text, e.clientX, e.clientY) });
  }, true);

  // Links: same-site links keep ?review=1; anything leaving the site is blocked.
  function handleLink(e) {
    const a = e.target instanceof Element ? e.target.closest('a[href]') : null;
    if (!a) return;
    let url;
    try { url = new URL(a.getAttribute('href'), location.href); } catch (_) { return; }
    if (url.protocol === 'javascript:') return;
    const here = new URL(location.href);
    if ((url.protocol === 'http:' || url.protocol === 'https:') && url.origin === here.origin && url.pathname.startsWith(prefix)) {
      if (url.searchParams.get('review') !== '1') {
        url.searchParams.set('review', '1');
        a.setAttribute('href', url.href);
      }
      return;
    }
    e.preventDefault();
    toast(BLOCKED_TEXT);
    post('cd-site-blocked', { href: url.href });
  }

  document.addEventListener('click', (e) => {
    if (isOverlay(e.target)) return;
    if (mode !== 'comment') { if (e.button === 0) handleLink(e); return; }
    e.preventDefault();
    e.stopPropagation();
    if (selectionPinned) { selectionPinned = false; return; }
    const el = e.target instanceof Element ? e.target : null;
    if (!el) return;
    const range = document.createRange();
    range.selectNodeContents(el);
    post('cd-site-pin', { pin: pinFor(el, range, rangeText(range), e.clientX, e.clientY) });
  }, true);
  document.addEventListener('auxclick', (e) => { if (!isOverlay(e.target)) handleLink(e); }, true);

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && mode === 'comment') setMode('interact');
  }, true);

  // ---- page changes ----
  let lastKey = '';
  let isReady = false;
  function pageChanged(href) {
    currentHref = href || location.href;
    if (!isReady) return; // ready reports the page as it is then
    const p = page();
    const key = p.path + '\n' + p.route;
    if (key === lastKey) return;
    lastKey = key;
    post('cd-site-page-change', p);
  }
  window.addEventListener('hashchange', () => pageChanged(location.href));
  window.addEventListener('popstate', () => pageChanged(location.href));
  window.addEventListener('cd-site-navigate', (e) => pageChanged(e.detail && e.detail.href));

  let redrawRaf = 0;
  const redraw = () => {
    if (redrawRaf) return;
    redrawRaf = requestAnimationFrame(() => { redrawRaf = 0; drawPins(); });
  };
  window.addEventListener('resize', redraw);
  window.addEventListener('scroll', redraw, true);

  // ---- messages from the parent: its window only, known types only ----
  window.addEventListener('message', (e) => {
    if (e.source !== window.parent) return;
    const d = e.data;
    if (!d || typeof d !== 'object' || typeof d.type !== 'string' || !TYPES.includes(d.type)) return;
    // The parent's listener may start after this page's ready: its hello asks for it again.
    if (d.type === 'cd-site-hello') { if (isReady) ready(); }
    else if (d.type === 'cd-site-set-mode') setMode(d.mode);
    else if (d.type === 'cd-site-clear-pins') { shown = []; drawPins(); }
    else if (d.type === 'cd-site-show-pins') {
      overlay();
      shown = (Array.isArray(d.pins) ? d.pins : []).map((p) => {
        const el = p && typeof p === 'object' ? resolve(p) : null;
        return el ? { el, label: clip(String(p.label === undefined ? '' : p.label), 4), id: p.id } : null;
      }).filter(Boolean);
      drawPins();
    } else if (d.type === 'cd-site-scroll-to') {
      const el = resolve(d);
      if (!el) return;
      el.scrollIntoView({ block: 'center', behavior: 'smooth' });
      setTimeout(() => flash(el), 350);
    }
  });

  function ready() {
    isReady = true;
    overlay();
    const p = page();
    lastKey = p.path + '\n' + p.route;
    post('cd-site-ready', Object.assign(p, { mode }));
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', ready, { once: true });
  else ready();

  const own = (name) => Object.prototype.hasOwnProperty.call(window, name);
  Object.defineProperty(window, '__annotarySite', {
    value: Object.freeze({
      v: V,
      prefix,
      shimmed: Object.freeze({
        localStorage: own('localStorage'),
        sessionStorage: own('sessionStorage'),
        cookie: Object.prototype.hasOwnProperty.call(document, 'cookie'),
      }),
    }),
  });
})();
