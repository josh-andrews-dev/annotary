/* Questions (docs/dev/questions.md): the Decision Cards, the table's status pills and a Thread
   Question's buttons the server drew (`server/qview.rs`) answer with
   PUT /api/v1/docs/{id}/questions/{key}/answer, optimistic with rollback; the live feed's
   `question.answered` re-reads GET …/questions. This script only flips pressed states, voters,
   notes, state words and counts; the markup is the server's, a Thread card is redrawn with
   `cd.refreshCard`. Only on a page whose Version has Questions; every request goes through
   `cd.api` (the transport, so embed mode works). */
/* `app.js` starts after the first frame (`main` behind rAF + a task), so this waits for this
   page's `window.cd` (`cd.app` is its `.cd-app`). Embed mode writes the next page into the same
   realm: a stale timer stops once its embed generation is not the current one. */
(function () {
  'use strict';
  var tries = 0;
  var E = window.AnnotaryEmbed;
  function boot() {
    if (E && !E.current()) return;
    var cd = window.cd;
    if (cd && cd.app === document.querySelector('.cd-app')) init(cd, E);
    else if (++tries < 200) setTimeout(boot, 25);
  }
  if (window.requestAnimationFrame) requestAnimationFrame(function () { setTimeout(boot, 0); });
  else setTimeout(boot, 0);
})();

function init(cd, E) {
  'use strict';
  var D = cd.data();
  if (!D || !D.questions) return;
  var app = cd.app;
  var docEl = document.getElementById('cd-doc');
  var panel = document.getElementById('cd-dpanel');
  var opener = document.getElementById('cd-qopen');
  var Q = {};
  D.questions.forEach(function (q) { Q[q.key] = q; });
  var busy = {};
  /* A newer Version was pushed: this page's text is not the head's, so it may not answer. */
  var locked = !(D.version === D.head && D.can_comment && !D.deleted);
  function $$(sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); }
  function lock() {
    locked = true;
    $$('.cd-qopt,.cd-dopt,.cd-dsave,.cd-ddiscuss').forEach(function (b) { b.disabled = true; });
    $$('.cd-dnote').forEach(function (n) { n.hidden = true; });
    var a = document.getElementById('cd-qaccept');
    if (a) a.hidden = true;
  }
  function sel(key) { return '[data-q="' + key.replace(/["\\]/g, '') + '"]'; }
  function mineOf(q) {
    for (var i = 0; i < q.answers.length; i++) if (q.answers[i].by === D.me) return q.answers[i];
    return null;
  }
  function mine(q) { var a = mineOf(q); return a ? a.option : null; }
  function label(q, o) {
    if (o === 'other') return 'Other';
    var f = q.options.filter(function (x) { return x.id === o; })[0];
    return (f && f.label) || o;
  }
  function handle(a) { return '@' + a.by + (a.changed ? '*' : ''); }
  /* The same words as `qview::who_text`. */
  function who(q) {
    var groups = [];
    q.answers.forEach(function (a) {
      var g = groups.filter(function (x) { return x.o === a.option; })[0];
      if (g) g.h.push(handle(a)); else groups.push({ o: a.option, h: [handle(a)] });
    });
    if (!groups.length) return 'No answer yet';
    return groups.map(function (g) { return label(q, g.o) + ' ' + g.h.join(', '); }).join(' · ');
  }
  /* The same state as `qview::status`: [class, words]. */
  function status(q) {
    if (q.decided) {
      var d = String(q.decided).trim();
      var lead = (/^[\p{L}\p{N}-]*/u.exec(d) || [''])[0];
      var known = lead.toLowerCase() === 'other' || q.options.some(function (o) { return o.id === lead; });
      return ['done', 'Decided: ' + (known ? lead : (d.length > 24 ? d.slice(0, 24) + '…' : d))];
    }
    var m = mine(q);
    return m ? ['mine', 'Answered: ' + (m === 'other' ? 'Other' : m)] : ['open', 'Needs answer'];
  }
  function setState(el, st) {
    el.classList.remove('cd-dst-open', 'cd-dst-mine', 'cd-dst-done');
    el.classList.add('cd-dst-' + st[0]);
  }
  function paint(key) {
    var q = Q[key];
    if (!q) return;
    var m = mine(q);
    var st = status(q);
    $$(sel(key)).forEach(function (el) {
      if (el.classList.contains('cd-qpill')) {
        setState(el, st);
        el.textContent = key + ' · ' + st[1] + ' →';
        return;
      }
      $$('.cd-qopt,.cd-dopt', el).forEach(function (b) { b.setAttribute('aria-pressed', String(b.getAttribute('data-o') === m)); });
      if (el.classList.contains('cd-dcard')) {
        setState(el, st);
        var s = el.querySelector('.cd-dstate');
        if (s) s.textContent = st[1];
        $$('.cd-dopt', el).forEach(function (b) {
          var v = b.querySelector('.cd-dvote');
          if (!v) return;
          v.textContent = '';
          q.answers.filter(function (a) { return a.option === b.getAttribute('data-o'); }).forEach(function (a) {
            var t = document.createElement('span');
            t.className = 'cd-dv';
            t.textContent = handle(a);
            v.appendChild(t);
          });
        });
        var ul = el.querySelector('.cd-dnotes');
        if (ul) {
          ul.textContent = '';
          q.answers.forEach(function (a) {
            if (!a.note || !String(a.note).trim()) return;
            var li = document.createElement('li');
            var b = document.createElement('b');
            b.textContent = handle(a);
            li.appendChild(b);
            li.appendChild(document.createTextNode(' ' + a.note));
            ul.appendChild(li);
          });
          ul.hidden = !ul.firstChild;
        }
      }
      if (!q.decided) $$('.cd-qwho', el).forEach(function (w) { w.textContent = who(q); });
    });
    summary();
  }
  function table() { return D.questions.map(function (q) { return Q[q.key]; }).filter(function (q) { return q.source === 'table'; }); }
  function pending() { return table().filter(function (q) { return !q.decided && q.rec && !mine(q); }); }
  function summary() {
    var t = table();
    var done = t.filter(function (q) { return q.decided || mine(q); }).length;
    var k = pending().length;
    var s = document.getElementById('cd-qsum');
    if (s) s.textContent = done + ' of ' + t.length + ' answered';
    var n = document.getElementById('cd-qopen-n');
    if (n) n.textContent = done + '/' + t.length;
    if (opener) opener.title = done + ' of ' + t.length + ' answered';
    var tn = document.getElementById('cd-tabn-d');
    if (tn) tn.textContent = done + '/' + t.length;
    var b = document.getElementById('cd-qaccept');
    if (b) { b.textContent = 'Accept recommended (' + k + ')'; b.hidden = locked || !k; }
  }
  function path(key) { return '/api/v1/docs/' + encodeURIComponent(D.id) + '/questions/' + encodeURIComponent(key) + '/answer'; }
  function answer(key, option, note) {
    var q = Q[key];
    var before = JSON.parse(JSON.stringify(q));
    q.answers = q.answers.filter(function (a) { return a.by !== D.me; });
    if (option) q.answers.push({ by: D.me, option: option, at: new Date().toISOString(), version: D.version, changed: false, note: note || null });
    paint(key);
    busy[key] = (busy[key] || 0) + 1;
    var body = { option: option, version: D.version };
    if (note) body.note = note;
    /* The Version this page shows, never `D.head`: the server refuses it once it is not the head. */
    return cd.api('PUT', path(key), body).then(function (r) {
      busy[key]--;
      if (!r.ok) {
        Q[key] = before;
        if (r.code === 'not_head') lock();
        paint(key);
        cd.toast('Answer to ' + key + ' not saved: ' + r.error);
        return false;
      }
      if (r.json && r.json.question) { Q[key] = r.json.question; paint(key); }
      if (Q[key].thread) cd.refreshCard(Q[key].thread);
      return true;
    });
  }

  /* ---------- the panel ---------- */
  function showPanel(on) {
    if (!panel) return;
    if (window.cdSite) { if (on) window.cdSite.tab('decisions'); return; }
    panel.hidden = !on;
    app.classList.toggle('cd-dopen', on);
    if (opener) opener.setAttribute('aria-expanded', String(on));
  }
  function focusCard(key) {
    var card = panel && panel.querySelector('.cd-dcard' + sel(key));
    if (!card) return;
    showPanel(true);
    if (card.tagName === 'DETAILS') card.open = true;
    var list = card.closest('.cd-dlist');
    if (list) list.scrollTop += card.getBoundingClientRect().top - list.getBoundingClientRect().top - 8;
    $$('.cd-dfocus').forEach(function (c) { c.classList.remove('cd-dfocus'); });
    card.classList.add('cd-dfocus');
    setTimeout(function () { card.classList.remove('cd-dfocus'); }, 1600);
    var first = card.querySelector('.cd-dopt:not(:disabled)') || card.querySelector('summary');
    if (first) first.focus({ preventScroll: true });
  }
  function accept() {
    if (locked) return;
    pending().reduce(function (chain, q) { return chain.then(function () { return answer(q.key, q.rec); }); }, Promise.resolve());
  }

  /* ---------- Other…: a note inside the card ---------- */
  function noteBox(card) { return card.querySelector('.cd-dnote'); }
  function openNote(card, key) {
    var box = noteBox(card);
    if (!box) return;
    var a = mineOf(Q[key]);
    var ta = box.querySelector('textarea');
    if (box.hidden && a && a.option === 'other') ta.value = a.note || '';
    box.hidden = false;
    ta.focus();
  }

  /* ---------- Discuss in Thread: the Question's Thread, opened only when asked ---------- */
  function discuss(key) {
    var q = Q[key];
    if (locked || D.version !== D.head) { cd.toast('A newer Version was pushed — go to head to answer it.'); return; }
    var card = q.thread && docEl && docEl.querySelector('.cd-thread[data-t="' + q.thread + '"]');
    // A site: the Thread is on the Question's page, so the frame (and the rail's filter) goes there.
    var p = String((card && card.getAttribute('data-page')) || q.page || '').split('#')[0];
    if (D.site && D.site.pages.indexOf(p) < 0) p = D.site.entry;
    if (window.cdSite) { window.cdSite.tab('threads'); window.cdSite.go(p); } else showPanel(false);
    if (card) {
      cd.select(q.thread, true);
      var reply = card.querySelector('[data-act="reply"]');
      if (reply) reply.click();
      return;
    }
    var done = function (tid) { Q[key].thread = tid; };
    if (D.site) {
      // A site's Question Thread is a page Thread on its page (the entry when it names none).
      cd.openComposer({ kind: 'site', label: '<span class="cd-kind">' + key.replace(/[&<>"]/g, '') + '</span>', json: { subject: 'html_page', path: p, question: key }, done: done });
      var c = docEl && docEl.querySelector('.cd-composer');
      if (c) c.setAttribute('data-page', p);
      return;
    }
    cd.openComposer({ kind: 'question', key: key, line: q.place ? q.place.a : q.row, done: done });
  }

  function reload() {
    var v = D.version !== D.head ? '?version=' + D.version : '';
    cd.api('GET', '/api/v1/docs/' + encodeURIComponent(D.id) + '/questions' + v).then(function (r) {
      if (!r.ok || !r.json) return;
      r.json.questions.forEach(function (q) {
        if (busy[q.key]) return;
        Q[q.key] = q;
        paint(q.key);
      });
    });
  }
  window.cdq = function (ev) {
    if (E && !E.current()) return;
    var p = ev.payload || {};
    if (ev.type === 'question.answered') {
      if (ev.by === D.me && busy[p.key]) return;
      reload();
    } else if (ev.type === 'version.pushed' && +p.version > D.version) {
      lock();
    } else if (ev.type === 'thread.created' && p.options) {
      reload(); // a Question asked mid-review: its card's buttons answer once it is in `Q`
    } else if (ev.type === 'thread.created' && p.question && Q[p.question]) {
      Q[p.question].thread = p.thread;
    }
  };

  document.addEventListener('click', function (e) {
    var b = e.target.closest('.cd-qopt,.cd-dopt,.cd-dsave,.cd-dcancel,.cd-ddiscuss,.cd-qpill,.cd-dclose,#cd-qaccept,#cd-qopen');
    if (!b || b.disabled) return;
    if (b.id === 'cd-qaccept') { e.preventDefault(); accept(); return; }
    if (b.id === 'cd-qopen') { e.preventDefault(); showPanel(window.cdSite ? true : panel && panel.hidden); return; }
    if (b.classList.contains('cd-dclose')) { e.preventDefault(); showPanel(false); if (opener) opener.focus(); return; }
    var host = b.closest('[data-q]');
    var key = host && host.getAttribute('data-q');
    if (!key || !Q[key]) return;
    e.preventDefault();
    e.stopPropagation();
    if (b.classList.contains('cd-qpill')) { focusCard(key); return; }
    if (b.classList.contains('cd-ddiscuss')) { discuss(key); return; }
    if (b.classList.contains('cd-dcancel')) { noteBox(host).hidden = true; return; }
    if (b.classList.contains('cd-dsave')) {
      var text = noteBox(host).querySelector('textarea').value.trim();
      answer(key, 'other', text).then(function (ok) { if (ok) noteBox(host).hidden = true; });
      return;
    }
    var o = b.getAttribute('data-o');
    if (o === 'other' && b.classList.contains('cd-dopt')) { openNote(host, key); return; }
    var box = b.classList.contains('cd-dopt') && noteBox(host);
    if (box) box.hidden = true;
    answer(key, b.getAttribute('aria-pressed') === 'true' ? null : o);
  }, true);
  document.addEventListener('keydown', function (e) {
    var t = e.target;
    if (t && t.classList && t.classList.contains('cd-dnote-in')) {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); t.closest('.cd-dnote').hidden = true; }
      else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); var s = t.closest('.cd-dcard').querySelector('.cd-dsave'); if (s) s.click(); }
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (t && t.matches && t.matches('input,textarea,select,[contenteditable]')) return;
    if (e.key === 'Escape' && panel && !panel.hidden && !window.cdSite && panel.contains(t)) {
      e.preventDefault();
      e.stopPropagation();
      showPanel(false);
      if (opener) opener.focus();
      return;
    }
    if (app.getAttribute('data-cd-keys') === 'off') return;
    // K: Accept recommended, while the focus is in the Decisions panel.
    if ((e.key === 'k' || e.key === 'K') && panel && !panel.hidden && panel.contains(t)) {
      e.preventDefault();
      e.stopImmediatePropagation();
      accept();
    }
  }, true);
  if (locked) lock();
}
