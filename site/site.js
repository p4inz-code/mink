// Small extras. Every page works without this file. It colours code, adds copy buttons, replays the terminal
// demo, and adds a soft highlight that follows the pointer on cards.
(function () {
  'use strict';
  var reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var KEYWORDS = /\b(fn|let|mut|for|in|while|if|else|return|mod|loop|match|struct|enum)\b/g;
  function escape(text) { return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); }
  function colour(source) {
    return source.replace(/\s+$/, '').split('\n').map(function (line) {
      var comment = '';
      var at = line.indexOf('//');
      if (at >= 0) { comment = '<span class="cm">' + escape(line.slice(at)) + '</span>'; line = line.slice(0, at); }
      var parts = line.split(/("(?:[^"\\]|\\.)*")/);
      var html = parts.map(function (part, i) {
        if (i % 2 === 1) return '<span class="st">' + escape(part) + '</span>';
        return escape(part).replace(KEYWORDS, '<span class="kw">$1</span>').replace(/\b(\d+)\b/g, '<span class="nu">$1</span>');
      }).join('');
      return '<span class="ln">' + html + comment + '</span>';
    }).join('\n');
  }
  document.querySelectorAll('pre.code').forEach(function (pre) { pre.innerHTML = colour(pre.textContent); });
  document.querySelectorAll('.window > pre').forEach(function (pre) { pre.innerHTML = colour(pre.textContent); });

  // Copy buttons.
  function copyText(node) {
    var text = node.textContent;
    if (node.classList.contains('hash')) { var m = text.match(/[0-9a-f]{64}/i); if (m) text = m[0]; }
    return text.replace(/\s+$/, '');
  }
  function addCopy(node, host) {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'copy';
    var words = document.body.dataset;
    var label = words.copy || 'Copy';
    btn.textContent = label;
    btn.addEventListener('click', function () {
      var text = copyText(node);
      var done = function (ok) {
        btn.textContent = ok ? (words.copied || 'Copied') : (words.press || 'Press Ctrl+C');
        setTimeout(function () { btn.textContent = label; }, 1600);
      };
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(function () { done(true); }, function () { done(false); });
      } else {
        var range = document.createRange(); range.selectNodeContents(node);
        var sel = window.getSelection(); sel.removeAllRanges(); sel.addRange(range); done(false);
      }
    });
    host.appendChild(btn);
  }
  document.querySelectorAll('pre.code').forEach(function (pre) { var host = pre.closest('.card'); if (host && !pre.closest('details')) { host.classList.add('has-copy'); addCopy(pre, host); } });
  document.querySelectorAll('.cmd, .hash').forEach(function (node) { var host = node.parentElement; host.classList.add('has-copy'); addCopy(node, host); });

  // Terminal demo: types the commands of the hero window once, as a replay. Without this the final state shows.
  var run = document.querySelector('.window .run pre');
  if (run && !reduce) {
    var lines = run.textContent.split('\n');
    var final = run.innerHTML;
    var bar = document.querySelector('.window .bar');
    var timer = null;
    var play = function () {
      clearTimeout(timer);
      run.textContent = '';
      var i = 0;
      var shown = '';
      var next = function () {
        if (i >= lines.length) { run.innerHTML = final; return; }
        var line = lines[i++];
        if (line.indexOf('PS>') === 0) {
          var typed = 'PS> ';
          var rest = line.slice(4);
          var c = 0;
          var type = function () {
            run.textContent = shown + typed + rest.slice(0, c);
            if (c < rest.length) { c++; timer = setTimeout(type, 35); }
            else { shown += line + '\n'; timer = setTimeout(next, 320); }
          };
          type();
        } else {
          shown += line + (i < lines.length ? '\n' : '');
          run.textContent = shown;
          timer = setTimeout(next, 220);
        }
      };
      next();
    };
    if (bar) {
      var replay = document.createElement('button');
      replay.type = 'button'; replay.className = 'replay'; replay.textContent = 'Replay';
      replay.setAttribute('aria-label', 'Replay the terminal demo');
      replay.addEventListener('click', play);
      bar.insertBefore(replay, bar.lastElementChild);
    }
    var seen = false;
    if ('IntersectionObserver' in window) {
      new IntersectionObserver(function (entries) {
        entries.forEach(function (e) { if (e.isIntersecting && !seen) { seen = true; play(); } });
      }, { threshold: 0.4 }).observe(document.querySelector('.window'));
    }
  }

  if (!reduce) {
    document.querySelectorAll('.card').forEach(function (card) {
      card.addEventListener('pointermove', function (event) {
        var box = card.getBoundingClientRect();
        card.style.setProperty('--mx', (event.clientX - box.left) + 'px');
        card.style.setProperty('--my', (event.clientY - box.top) + 'px');
      });
    });
  }

  // The language menu closes when you click elsewhere or press Escape.
  var lang = document.querySelector('details.lang');
  if (lang) {
    document.addEventListener('click', function (e) { if (!lang.contains(e.target)) lang.open = false; });
    document.addEventListener('keydown', function (e) { if (e.key === 'Escape' && lang.open) { lang.open = false; lang.querySelector('summary').focus(); } });
  }

  // The home code box leans toward the pointer. Only with a real pointer and when motion is welcome.
  var hero = document.querySelector('.hero.home');
  var stage = hero && hero.querySelector('.tabs');
  if (stage && !reduce && window.matchMedia('(hover: hover) and (min-width: 1100px)').matches) {
    var waiting = false, px = 0, py = 0;
    hero.addEventListener('pointermove', function (e) {
      var box = stage.getBoundingClientRect();
      px = Math.max(-1, Math.min(1, (e.clientX - box.left - box.width / 2) / box.width));
      py = Math.max(-1, Math.min(1, (e.clientY - box.top - box.height / 2) / box.height));
      if (waiting) return;
      waiting = true;
      requestAnimationFrame(function () {
        waiting = false;
        stage.style.setProperty('--ry', (-9 + px * 7).toFixed(2) + 'deg');
        stage.style.setProperty('--rx', (4 - py * 5).toFixed(2) + 'deg');
        stage.style.setProperty('--gx', (50 + px * 45).toFixed(1) + '%');
        stage.style.setProperty('--gy', (30 + py * 40).toFixed(1) + '%');
      });
    });
    hero.addEventListener('pointerleave', function () { ['--rx', '--ry', '--gx', '--gy'].forEach(function (v) { stage.style.removeProperty(v); }); });
  }

  // The report form builds a link that fills in the matching GitHub issue form. Nothing is sent from here.
  var form = document.getElementById('report');
  if (form) {
    form.hidden = false;
    var kinds = form.querySelectorAll('input[name=kind]');
    var show = function () {
      var bug = form.querySelector('input[name=kind]:checked').value === 'bug';
      form.querySelectorAll('.field.bug, .field.idea').forEach(function (f) {
        var on = f.classList.contains(bug ? 'bug' : 'idea');
        f.hidden = !on;
        f.querySelectorAll('input, select, textarea').forEach(function (c) { c.disabled = !on; });
      });
    };
    kinds.forEach(function (k) { k.addEventListener('change', show); });
    show();
    form.addEventListener('submit', function (event) {
      event.preventDefault();
      var bug = form.querySelector('input[name=kind]:checked').value === 'bug';
      var url = form.action + '?template=' + (bug ? 'bug_report.yml' : 'feature_request.yml');
      var cut = false;
      form.querySelectorAll('input[type=text], input:not([type]), select, textarea').forEach(function (c) {
        if (c.disabled || !c.value) return;
        var value = c.value;
        // GitHub refuses very long addresses, so stop adding before that and say so.
        while (value && url.length + encodeURIComponent(value).length > 7000) { value = value.slice(0, Math.floor(value.length * 0.8)); cut = true; }
        if (value) url += '&' + c.name + '=' + encodeURIComponent(value);
      });
      document.getElementById('toolong').hidden = !cut;
      window.open(url, '_blank', 'noopener');
    });
  }

  // Documentation search: loads the heading index once and filters it as you type.
  var box = document.getElementById('docsearch');
  var list = document.getElementById('docresults');
  if (box && list) {
    var entries = null;
    var map = null;
    var load = function () {
      if (entries) return Promise.resolve();
      return Promise.all([fetch('search-index.json').then(function (r) { return r.json(); }), fetch('docs-map.json').then(function (r) { return r.json(); })])
        .then(function (r) { entries = r[0]; map = r[1]; })
        .catch(function () { entries = []; map = {}; });
    };
    var render = function () {
      var q = box.value.trim().toLowerCase();
      list.textContent = '';
      if (q.length < 2 || !entries) return;
      var words = q.split(/\s+/);
      var scored = [];
      entries.forEach(function (e) {
        var title = e.t.toLowerCase();
        var ok = words.every(function (w) { return title.indexOf(w) >= 0; });
        if (!ok) return;
        var score = (title === q ? 0 : title.indexOf(q) === 0 ? 1 : title.indexOf(q) > 0 ? 2 : 3) * 10 + e.l;
        scored.push({ e: e, s: score });
      });
      scored.sort(function (a, b) { return a.s - b.s; });
      scored.slice(0, 12).forEach(function (x) {
        var doc = map[x.e.d];
        if (!doc) return;
        var li = document.createElement('li');
        var a = document.createElement('a');
        a.href = doc.file + '#' + x.e.a;
        var t = document.createElement('span'); t.textContent = x.e.t;
        var d = document.createElement('small'); d.textContent = doc.title;
        a.appendChild(t); a.appendChild(d); li.appendChild(a); list.appendChild(li);
      });
      if (!list.children.length) {
        var none = document.createElement('li');
        var s = document.createElement('small'); s.style.padding = '6px 12px'; s.style.display = 'block'; s.textContent = 'No headings match. Try fewer words.';
        none.appendChild(s); list.appendChild(none);
      }
    };
    box.addEventListener('focus', load);
    box.addEventListener('input', function () { load().then(render); });
    document.addEventListener('keydown', function (ev) {
      if (ev.key === '/' && document.activeElement !== box && !/input|textarea/i.test(document.activeElement.tagName)) { ev.preventDefault(); box.focus(); }
      if (ev.key === 'Escape' && document.activeElement === box) { box.value = ''; list.textContent = ''; box.blur(); }
    });
  }

  // Hero line: each word eases in once. Skipped for reduced motion.
  var h1 = document.querySelector('.hero h1');
  if (h1 && !reduce && !h1.dataset.split) {
    h1.dataset.split = '1';
    var words = h1.textContent.trim().split(/\s+/);
    h1.setAttribute('aria-label', words.join(' '));
    h1.textContent = '';
    words.forEach(function (word, i) {
      var span = document.createElement('span');
      span.className = 'w'; span.setAttribute('aria-hidden', 'true'); span.style.setProperty('--i', i);
      span.textContent = word;
      h1.appendChild(span);
      if (i < words.length - 1) h1.appendChild(document.createTextNode(' '));
    });
  }

  // Compile-stage labels on the left edge follow how far down the page you are: lex, parse, check, emit.
  if (!document.querySelector('.stages') && document.querySelector('main')) {
    var rail = document.createElement('div');
    rail.className = 'stages'; rail.setAttribute('aria-hidden', 'true');
    var names = ['lex', 'parse', 'check', 'emit'];
    names.forEach(function (n) { var s = document.createElement('span'); s.textContent = n; rail.appendChild(s); });
    document.body.appendChild(rail);
    var tick = function () {
      var max = document.documentElement.scrollHeight - window.innerHeight;
      var at = max > 0 ? Math.min(names.length - 1, Math.floor((window.scrollY / max) * names.length * 0.999)) : 0;
      rail.childNodes.forEach(function (s, i) { s.classList.toggle('on', i === at); });
    };
    window.addEventListener('scroll', tick, { passive: true });
    tick();
  }

  // Documentation search: loads the heading index once and filters it as you type.
  var box = document.getElementById('docsearch');
  var list = document.getElementById('docresults');
  if (box && list) {
    var entries = null;
    var map = null;
    var load = function () {
      if (entries) return Promise.resolve();
      return Promise.all([fetch('search-index.json').then(function (r) { return r.json(); }), fetch('docs-map.json').then(function (r) { return r.json(); })])
        .then(function (r) { entries = r[0]; map = r[1]; })
        .catch(function () { entries = []; map = {}; });
    };
    var render = function () {
      var q = box.value.trim().toLowerCase();
      list.textContent = '';
      if (q.length < 2 || !entries) return;
      var words = q.split(/\s+/);
      var scored = [];
      entries.forEach(function (e) {
        var title = e.t.toLowerCase();
        var ok = words.every(function (w) { return title.indexOf(w) >= 0; });
        if (!ok) return;
        var score = (title === q ? 0 : title.indexOf(q) === 0 ? 1 : title.indexOf(q) > 0 ? 2 : 3) * 10 + e.l;
        scored.push({ e: e, s: score });
      });
      scored.sort(function (a, b) { return a.s - b.s; });
      scored.slice(0, 12).forEach(function (x) {
        var doc = map[x.e.d];
        if (!doc) return;
        var li = document.createElement('li');
        var a = document.createElement('a');
        a.href = doc.file + '#' + x.e.a;
        var t = document.createElement('span'); t.textContent = x.e.t;
        var d = document.createElement('small'); d.textContent = doc.title;
        a.appendChild(t); a.appendChild(d); li.appendChild(a); list.appendChild(li);
      });
      if (!list.children.length) {
        var none = document.createElement('li');
        var s = document.createElement('small'); s.style.padding = '6px 12px'; s.style.display = 'block'; s.textContent = 'No headings match. Try fewer words.';
        none.appendChild(s); list.appendChild(none);
      }
    };
    box.addEventListener('focus', load);
    box.addEventListener('input', function () { load().then(render); });
    document.addEventListener('keydown', function (ev) {
      if (ev.key === '/' && document.activeElement !== box && !/input|textarea/i.test(document.activeElement.tagName)) { ev.preventDefault(); box.focus(); }
      if (ev.key === 'Escape' && document.activeElement === box) { box.value = ''; list.textContent = ''; box.blur(); }
    });
  }

  // Hero line: each word eases in once. Skipped for reduced motion.
  var h1 = document.querySelector('.hero h1');
  if (h1 && !reduce && !h1.dataset.split) {
    h1.dataset.split = '1';
    var words = h1.textContent.trim().split(/\s+/);
    h1.setAttribute('aria-label', words.join(' '));
    h1.textContent = '';
    words.forEach(function (word, i) {
      var span = document.createElement('span');
      span.className = 'w'; span.setAttribute('aria-hidden', 'true'); span.style.setProperty('--i', i);
      span.textContent = word;
      h1.appendChild(span);
      if (i < words.length - 1) h1.appendChild(document.createTextNode(' '));
    });
  }

  // Figures count up once when they scroll into view.
  if (!reduce && 'IntersectionObserver' in window) {
    var figs = document.querySelectorAll('.stats b');
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (!e.isIntersecting) return;
        io.unobserve(e.target);
        var node = e.target, m = node.textContent.match(/^(\d+(?:\.\d+)?)(.*)$/);
        if (!m) return;
        var end = parseFloat(m[1]), dec = (m[1].split('.')[1] || '').length, tail = m[2], t0 = null;
        if (end === 0) return;
        var step = function (t) {
          if (t0 === null) t0 = t;
          var k = Math.min(1, (t - t0) / 900), v = end * (1 - Math.pow(1 - k, 3));
          node.textContent = v.toFixed(dec) + tail;
          if (k < 1) requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
      });
    }, { threshold: 0.6 });
    figs.forEach(function (n) { io.observe(n); });
  }
})();
