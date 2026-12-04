/* The site review workbench (ADR 0003, docs/dev/sites.md): only on a site's Document and Compare
   pages. The frame shows the site from its content origin with the bridge (`site_bridge.js`), and
   this script is its parent: the Page Switcher, Interact | Comment, Desktop | Phone, the rail's
   tabs and page filter, pins (`cd-site-show-pins`) and jumps (`cd-site-scroll-to`), new page and
   pin Threads through `cd.openComposer`, and the content session renewed before it expires. The
   cards are the server's (`#cd-doc`), kept live by `app.js`; this only filters them. It shares a
   module script with questions.js, so it declares nothing outside this function. */
(function () {
  'use strict';
  var E = window.AnnotaryEmbed;
  var tries = 0;
  var V = 1;
  var MIN = 60000;

  function boot() {
    if (E && !E.current()) return;
    var app = document.querySelector('.cd-app');
    if (!app) return;
    if (app.classList.contains('cd-diffpage')) { compare(app); return; }
    var cd = window.cd;
    if (cd && cd.app === app) bench(cd, app);
    else if (++tries < 200) setTimeout(boot, 25);
  }
  if (window.requestAnimationFrame) requestAnimationFrame(function () { setTimeout(boot, 0); });
  else setTimeout(boot, 0);

  function esc(s) { return String(s).replace(/[&<>"]/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]; }); }
  function all(sel, root) { return Array.prototype.slice.call(root.querySelectorAll(sel)); }
  function encPath(p) { return String(p).split('/').map(encodeURIComponent).join('/'); }

  /* ---------- Compare Versions: one page of both Versions, side by side ---------- */
  function compare(app) {
    var sel = document.getElementById('cd-dxpage');
    if (!sel) return;
    function show(path) {
      all('.cd-dxside', app).forEach(function (s) {
        var pages = [];
        try { pages = JSON.parse(s.getAttribute('data-pages') || '[]'); } catch (e) { pages = []; }
        var f = s.querySelector('iframe');
        var gone = s.querySelector('.cd-dxgone');
        var has = pages.indexOf(path) >= 0;
        f.hidden = !has;
        gone.hidden = has;
        if (has) f.src = s.getAttribute('data-base') + encPath(path) + '?review=1';
      });
    }
    sel.addEventListener('change', function () { show(sel.value); });
  }

  /* ---------- the Document page of a site ---------- */
  function bench(cd, app) {
    var D = cd.data();
    var S = D && D.site;
    var frame = document.getElementById('cd-site-frame');
    var wb = document.getElementById('cd-wb');
    var docEl = document.getElementById('cd-doc');
    if (!S || !frame || !wb || !docEl) return;
    function $(sel) { return app.querySelector(sel); }
    var base = S.base_url;
    var page = S.entry;
    var route = '';
    var mode = 'interact';
    var scope = 'page';
    var ready = false;
    var pendingScroll = null;
    var canPin = D.version === D.head && D.can_comment && !D.deleted;
    var threadsPanel = $('#cd-wbthreads');
    var dpanel = $('#cd-dpanel');
    var tThreads = $('#cd-tab-threads');
    var tDec = $('#cd-tab-dec');
    var pgBtn = $('#cd-pgbtn');
    var pgMenu = $('#cd-pgmenu');
    var railBtn = $('#cd-railbtn');

    function send(type, body) {
      // The frame's origin is opaque ("null"): '*' is the only target that reaches it.
      if (frame.contentWindow) frame.contentWindow.postMessage(Object.assign({ type: type, v: V }, body || {}), '*');
    }
    function hrefOf(path, r) { return base + encPath(path) + '?review=1' + (r || ''); }
    function headMoved() { return !!$('#cd-newver'); }

    /* The content session lasts 15 minutes: renew it a little before, and open the page again on
       the new one (a link followed on an expired session would not load). */
    var renewAt = 0, renewTimer = 0, renewing = null;
    function schedule(exp) {
      var t = Date.parse(exp) - Date.now();
      if (!isFinite(t) || t < 2 * MIN || t > 16 * MIN) t = 13 * MIN; // a clock that disagrees with the server's
      renewAt = Date.now() + t - 90000;
      clearTimeout(renewTimer);
      renewTimer = setTimeout(renewAndReload, renewAt - Date.now());
    }
    // A failed renewal tries again each minute; a successful one reschedules itself (`schedule`).
    function renewAndReload() {
      renew().then(function (ok) {
        if (ok) { ready = false; frame.src = hrefOf(page, route); } else renewTimer = setTimeout(renewAndReload, MIN);
      });
    }
    function renew() {
      if (renewing) return renewing;
      renewing = cd.api('POST', '/api/v1/docs/' + encodeURIComponent(D.id) + '/content-session', { version: D.version }).then(function (r) {
        renewing = null;
        if (!r.ok || !r.json || !r.json.base_url) { cd.toast('Couldn\'t refresh the site preview: ' + (r.error || 'try reloading the page')); return false; }
        base = r.json.base_url;
        schedule(r.json.expires_at);
        return true;
      });
      return renewing;
    }
    schedule(S.expires_at);

    function go(path, r) {
      if (S.pages.indexOf(path) < 0) { cd.toast(path + ' isn\'t a page in this Version.'); return; }
      // Another #fragment of the page shown only scrolls the frame (no reload, so no new
      // cd-site-ready): it stays ready. Another page, or a renewal that worked, reloads it.
      if (!(path === page && routeOf(r))) ready = false;
      setPage(path, r || '');
      if (Date.now() > renewAt - 2 * MIN) renew().then(function (ok) { if (ok) ready = false; frame.src = hrefOf(page, route); });
      else frame.src = hrefOf(page, route);
    }
    function normal(path) {
      var p = typeof path === 'string' ? path : '';
      if (p === '' || p.slice(-1) === '/') p += 'index.html';
      return p;
    }
    /* What the frame reports is the site's to say, so it is trusted only as far as the Version's
       own pages: any other path keeps the last page (the frame's URLs are built from `page`), and a
       route is only a `#fragment`. */
    function pageOf(path, fallback) {
      if (typeof path !== 'string') return fallback;
      var p = normal(path);
      if (S.pages.indexOf(p) >= 0) return p;
      return path === '' && S.pages.indexOf(S.entry) >= 0 ? S.entry : fallback;
    }
    function routeOf(r) { return typeof r === 'string' && r.charAt(0) === '#' ? r.slice(0, 512) : ''; }
    function setPage(path, r) {
      page = pageOf(path, page);
      route = routeOf(r);
      var name = $('#cd-pgname'), pos = $('#cd-pgpos'), rt = $('#cd-route');
      if (name) name.textContent = page;
      if (pos) {
        var k = S.pages.indexOf(page);
        pos.textContent = k < 0 ? '' : (k + 1) + ' of ' + S.pages.length;
      }
      if (rt) { rt.textContent = route; rt.hidden = !route; }
      all('.cd-pgitem', pgMenu).forEach(function (b) { b.setAttribute('aria-checked', String(b.getAttribute('data-page') === page)); });
      filter();
    }

    /* ---------- the rail: filter by page, counts, pins ---------- */
    function item(tid) { return (cd.data().threads || []).filter(function (t) { return t.id === tid; })[0]; }
    function filter() {
      var here = 0, open = 0, byPage = {};
      all('.cd-thread', docEl).forEach(function (c) {
        if (c.classList.contains('cd-composer')) return;
        var p = c.getAttribute('data-page');
        var on = scope === 'all' || !p || p === page;
        c.classList.toggle('cd-offpage', !on);
        if (c.classList.contains('cd-resolved') || c.classList.contains('cd-pending')) return;
        open++;
        if (on) here++;
        if (p) byPage[p] = (byPage[p] || 0) + 1;
      });
      var dec = {};
      all('.cd-dcard.cd-dst-open .cd-dpage', app).forEach(function (b) {
        var p = (b.getAttribute('data-page') || '').split('#')[0];
        dec[p] = (dec[p] || 0) + 1;
      });
      ['#cd-tabn-t', '#cd-railn', '#cd-alln'].forEach(function (s) { var el = $(s); if (el) el.textContent = String(open); });
      var empty = $('#cd-wbempty');
      if (empty) empty.hidden = here > 0 || scope === 'all';
      all('.cd-pgitem', pgMenu).forEach(function (b) {
        var p = b.getAttribute('data-page'), parts = [];
        if (byPage[p]) parts.push(byPage[p] + ' open');
        if (dec[p]) parts.push(dec[p] + (dec[p] === 1 ? ' Decision' : ' Decisions'));
        b.querySelector('.cd-pgc').textContent = parts.join(' · ');
      });
    }
    function pinSpec(t) {
      if (!t.selector && !t.pq) return null;
      return { selector: t.selector || '', quote: t.pq ? { exact: t.pq } : undefined };
    }
    function showPins() {
      if (!ready) return;
      var pins = [];
      (cd.data().threads || []).forEach(function (t) {
        if (t.subject !== 'html_pin' || t.resolved || t.status === 'orphaned' || t.page !== page) return;
        var s = pinSpec(t);
        if (s) pins.push(Object.assign({ id: t.id, label: String(t.id).replace(/^t/, '') }, s));
      });
      send('cd-site-show-pins', { pins: pins });
    }
    var redraw = 0;
    new MutationObserver(function () {
      clearTimeout(redraw);
      redraw = setTimeout(function () { filter(); showPins(); }, 30);
    }).observe(docEl, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
    if (dpanel) new MutationObserver(function () { clearTimeout(redraw); redraw = setTimeout(filter, 30); })
      .observe(dpanel, { attributes: true, subtree: true, attributeFilter: ['class'] });

    function jump(tid) {
      var t = item(tid);
      if (!t || !t.page) return;
      var spec = pinSpec(t);
      if (t.page === page && ready) { if (spec) send('cd-site-scroll-to', spec); return; }
      pendingScroll = spec;
      if (t.page === page) return; // still loading: the scroll waits for ready
      go(t.page, t.route || '');
    }
    docEl.addEventListener('click', function (e) {
      var card = e.target.closest('.cd-thread[data-page]');
      if (!card || !e.target.closest('.cd-row') || e.target.closest('a,button,input,textarea,select')) return;
      jump(card.getAttribute('data-t'));
    });

    /* ---------- new Threads: a pin, a page, the whole site ---------- */
    function str(v) { return typeof v === 'string' && v ? v : undefined; }
    function canCompose() {
      if (headMoved()) { cd.toast('A newer Version was pushed — go to head to comment on it.'); return false; }
      return canPin;
    }
    function opened(path) {
      var c = docEl.querySelector('.cd-composer');
      if (c && path) c.setAttribute('data-page', path);
      filter();
    }
    function compose(pin) {
      if (!pin || typeof pin !== 'object' || !canCompose()) return;
      var path = pageOf(typeof pin.path === 'string' ? pin.path : page, page);
      var q = pin.quote && typeof pin.quote === 'object' ? pin.quote : null;
      var what = (q && str(q.exact)) || str(pin.text) || str(pin.selector) || '';
      if (what.length > 120) what = what.slice(0, 117) + '…';
      var tag = str(pin.tag_name);
      tab('threads');
      cd.openComposer({
        kind: 'site',
        label: '<span class="cd-kind">' + esc(path) + '</span>' + (tag ? '<code class="cd-pintag">&lt;' + esc(tag) + '&gt;</code>' : '') + '<q>' + esc(what) + '</q>',
        json: {
          subject: 'html_pin', path: path, route: str(routeOf(pin.route)), selector: str(pin.selector), tag_name: tag, text: str(pin.text),
          point: pin.point && typeof pin.point === 'object' ? { x: Math.round(+pin.point.x) || 0, y: Math.round(+pin.point.y) || 0 } : undefined,
          quote: q ? { exact: str(q.exact) || '', prefix: str(q.prefix), suffix: str(q.suffix) } : undefined
        }
      });
      opened(path);
    }
    var addPage = $('#cd-addpage'), addSite = $('#cd-addsite');
    if (addPage) addPage.addEventListener('click', function () {
      if (!canCompose()) return;
      cd.openComposer({ kind: 'site', label: '<span class="cd-kind">page</span><q>' + esc(page) + '</q>', json: { subject: 'html_page', path: page } });
      opened(page);
    });
    if (addSite) addSite.addEventListener('click', function () {
      if (!canCompose()) return;
      cd.openComposer({ kind: 'document' });
      opened(null);
    });

    /* ---------- the bridge ---------- */
    window.addEventListener('message', function (e) {
      if (!frame.contentWindow || e.source !== frame.contentWindow) return;
      var d = e.data;
      if (!d || typeof d !== 'object' || d.v !== V || typeof d.type !== 'string') return;
      switch (d.type) {
        case 'cd-site-ready':
          ready = true;
          setPage(d.path, d.route);
          if (mode !== 'interact') send('cd-site-set-mode', { mode: mode });
          showPins();
          if (pendingScroll) { send('cd-site-scroll-to', pendingScroll); pendingScroll = null; }
          break;
        case 'cd-site-page-change':
          setPage(d.path, d.route);
          showPins();
          break;
        case 'cd-site-mode':
          // The frame may only leave Comment mode (Escape there); entering it is the parent's.
          if (d.mode === 'interact') setMode('interact', true);
          break;
        case 'cd-site-pin': case 'cd-site-selection':
          if (mode === 'comment') compose(d.pin);
          break;
        case 'cd-site-blocked':
          cd.toast('External links are disabled during review.');
          break;
        default:
          break;
      }
    });
    // The frame may have loaded and sent its one ready before this listener existed: ask again.
    send('cd-site-hello');

    /* ---------- the site bar ---------- */
    function setMode(m, fromFrame) {
      if (m !== 'interact' && m !== 'comment') return;
      if (m === 'comment' && !canPin) return;
      mode = m;
      all('.cd-wbbar [data-mode]', app).forEach(function (b) { b.setAttribute('aria-pressed', String(b.getAttribute('data-mode') === m)); });
      wb.classList.toggle('cd-wb-comment', m === 'comment');
      if (!fromFrame) send('cd-site-set-mode', { mode: m });
    }
    function setWidth(w) {
      wb.classList.toggle('cd-wb-phone', w === 'phone');
      all('.cd-wbbar [data-width]', app).forEach(function (b) { b.setAttribute('aria-pressed', String(b.getAttribute('data-width') === w)); });
    }
    function setScope(s) {
      scope = s;
      all('.cd-wbfilter [data-scope]', app).forEach(function (b) { b.setAttribute('aria-pressed', String(b.getAttribute('data-scope') === s)); });
      filter();
    }
    $('#cd-wbbar').addEventListener('click', function (e) {
      var b = e.target.closest('[data-mode],[data-width]');
      if (!b || b.disabled) return;
      if (b.hasAttribute('data-mode')) setMode(b.getAttribute('data-mode'));
      else setWidth(b.getAttribute('data-width'));
    });
    threadsPanel.addEventListener('click', function (e) {
      var b = e.target.closest('[data-scope]');
      if (b) setScope(b.getAttribute('data-scope'));
    });

    function narrow() { return app.getBoundingClientRect().width < 900; }
    function railShown() { return narrow() ? wb.classList.contains('cd-wb-sheet') : !wb.classList.contains('cd-wb-norail'); }
    function setRail(on) {
      if (narrow()) wb.classList.toggle('cd-wb-sheet', on);
      else wb.classList.toggle('cd-wb-norail', !on);
      railBtn.setAttribute('aria-expanded', String(on));
    }
    railBtn.setAttribute('aria-expanded', String(railShown()));
    railBtn.addEventListener('click', function () { setRail(!railShown()); });
    window.addEventListener('resize', function () { railBtn.setAttribute('aria-expanded', String(railShown())); });

    function tab(name) {
      var dec = name === 'decisions' && !!dpanel;
      tThreads.setAttribute('aria-selected', String(!dec));
      tThreads.tabIndex = dec ? -1 : 0;
      if (tDec) { tDec.setAttribute('aria-selected', String(dec)); tDec.tabIndex = dec ? 0 : -1; }
      threadsPanel.hidden = dec;
      if (dpanel) dpanel.hidden = !dec;
      if (!railShown()) setRail(true);
    }
    if (dpanel) { dpanel.setAttribute('role', 'tabpanel'); dpanel.setAttribute('aria-labelledby', 'cd-tab-dec'); }
    $('.cd-tabs').addEventListener('click', function (e) {
      var t = e.target.closest('.cd-tab');
      if (t) tab(t === tDec ? 'decisions' : 'threads');
    });
    $('.cd-tabs').addEventListener('keydown', function (e) {
      if (!tDec || (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight')) return;
      e.preventDefault();
      var dec = tThreads.getAttribute('aria-selected') === 'true';
      tab(dec ? 'decisions' : 'threads');
      (dec ? tDec : tThreads).focus();
    });
    // questions.js opens the Decisions panel through this on a site.
    window.cdSite = { tab: tab, go: function (path) { if (path !== page) go(path, ''); } };

    // A Decision card's page chip opens that page here.
    app.addEventListener('click', function (e) {
      var chip = e.target.closest('.cd-dpage');
      if (!chip) return;
      e.preventDefault();
      var p = chip.getAttribute('data-page') || '';
      var i = p.indexOf('#');
      go(i < 0 ? p : p.slice(0, i), i < 0 ? '' : p.slice(i));
    });

    function showMenu(on) {
      pgMenu.hidden = !on;
      pgBtn.setAttribute('aria-expanded', String(on));
      if (on) {
        var cur = pgMenu.querySelector('[aria-checked="true"]') || pgMenu.querySelector('.cd-pgitem');
        if (cur) cur.focus();
      }
    }
    pgBtn.addEventListener('click', function () { showMenu(pgMenu.hidden); });
    pgMenu.addEventListener('click', function (e) {
      var b = e.target.closest('.cd-pgitem');
      if (!b) return;
      showMenu(false);
      pgBtn.focus();
      go(b.getAttribute('data-page'), '');
    });
    pgMenu.addEventListener('keydown', function (e) {
      var items = all('.cd-pgitem', pgMenu);
      var k = items.indexOf(document.activeElement);
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        var n = items[(k + (e.key === 'ArrowDown' ? 1 : items.length - 1)) % items.length];
        if (n) n.focus();
      } else if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        showMenu(false);
        pgBtn.focus();
      }
    });
    document.addEventListener('click', function (e) {
      if (!pgMenu.hidden && !e.target.closest('.cd-pgsw')) showMenu(false);
    });

    /* Keys (app.js has the rest): i / c Interact and Comment, ] the rail. Before app.js's own
       handler, which reads ] as "newer Version". */
    window.addEventListener('keydown', function (e) {
      if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
      var t = e.target;
      if (t && t.matches && t.matches('input,textarea,select,[contenteditable]')) return;
      if (e.key === 'Escape' && mode === 'comment') { setMode('interact'); return; }
      if (app.getAttribute('data-cd-keys') === 'off') return;
      if (e.key !== 'i' && e.key !== 'c' && e.key !== ']') return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === ']') setRail(!railShown());
      else setMode(e.key === 'i' ? 'interact' : 'comment');
    }, true);

    filter();
  }
})();
