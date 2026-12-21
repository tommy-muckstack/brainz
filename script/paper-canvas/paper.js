(() => {
  const NS = 'http://www.w3.org/2000/svg';
  /* Palette: #E6BE58 #FCF1D5 #D6E056 #5A83EB #403926 (+ white). fill = box fill, stroke = box border, line = connector color. */
  const PALETTE = [
    { n: 'white', fill: '#FFFFFF', stroke: '#E3E6E9', text: '#403926', line: '#403926' },
    { n: 'cream', fill: '#FCF1D5', stroke: '#FCF1D5', text: '#403926', line: '#403926' },
    { n: 'gold', fill: '#E6BE58', stroke: '#E6BE58', text: '#403926', line: '#E6BE58' },
    { n: 'lime', fill: '#D6E056', stroke: '#D6E056', text: '#403926', line: '#D6E056' },
    { n: 'blue', fill: '#5A83EB', stroke: '#5A83EB', text: '#FFFFFF', line: '#5A83EB' },
    { n: 'brown', fill: '#403926', stroke: '#403926', text: '#FFFFFF', line: '#403926' },
    { n: 'blush', fill: '#F6D5CB', stroke: '#F6D5CB', text: '#403926', line: '#403926' },
    { n: 'red', fill: '#D9533F', stroke: '#D9533F', text: '#FFFFFF', line: '#D9533F' },
    { n: 'lavender', fill: '#DCD2F4', stroke: '#DCD2F4', text: '#403926', line: '#403926' },
    { n: 'purple', fill: '#8A6BD1', stroke: '#8A6BD1', text: '#FFFFFF', line: '#8A6BD1' },
    { n: 'sage', fill: '#BFD9B4', stroke: '#BFD9B4', text: '#403926', line: '#403926' },
    { n: 'teal', fill: '#2F8F83', stroke: '#2F8F83', text: '#FFFFFF', line: '#2F8F83' },
    { n: 'sky', fill: '#BFD8F5', stroke: '#BFD8F5', text: '#403926', line: '#403926' },
    { n: 'orange', fill: '#EE8B3A', stroke: '#EE8B3A', text: '#403926', line: '#EE8B3A' },
  ];
  const $ = (s) => document.querySelector(s);
  const stage = $('#stage'),
    world = $('#world'),
    svg = $('#svg');
  const DEFAULT_TITLE = 'untitled canvas';
  let clip = null,
    pasteN = 0,
    guideSvg = '',
    multi = new Set();
  let S = { boxes: [], lines: [] },
    view = { x: 0, y: 0, z: 1 },
    cur = 0,
    title = DEFAULT_TITLE,
    sel = null,
    editing = null,
    editPre = null,
    hist = [],
    redo = [],
    saveT = 0;
  const els = new Map();

  const nid = (p) => p + Math.random().toString(36).slice(2, 9);
  const sn = (v) => Math.round(v / 8) * 8;
  const getBox = (id) => S.boxes.find((b) => b.id === id);
  const getLine = (id) => S.lines.find((l) => l.id === id);
  const pal = (i) => PALETTE[(i | 0) % PALETTE.length] || PALETTE[0];
  // Objects are flat. Share immutable strings such as pasted image data across undo steps.
  function copyScene() {
    return { boxes: S.boxes.map((b) => ({ ...b })), lines: S.lines.map((l) => ({ ...l })) };
  }
  function snap() {
    hist.push(copyScene());
    if (hist.length > 100) hist.shift();
    redo = [];
  }

  function toWorld(e) {
    const r = stage.getBoundingClientRect();
    return { x: (e.clientX - r.left - view.x) / view.z, y: (e.clientY - r.top - view.y) / view.z };
  }

  /* ---------- rendering ---------- */
  function mkBox(b) {
    const el = document.createElement('div');
    el.className = 'box';
    el.dataset.id = b.id;
    el.innerHTML =
      '<div class="txt" spellcheck="false"></div>' +
      (b.img ? '<img alt="" draggable="false">' : '') +
      ['n', 'e', 's', 'w', 'nw', 'ne', 'sw', 'se']
        .map((k) => '<i class="rh ' + k + '" data-h="' + k + '"></i>')
        .join('') +
      ['t', 'r', 'b', 'l'].map((k) => '<i class="dt ' + k + '" data-d="' + k + '"></i>').join('');
    return el;
  }
  function fit(el) {
    const t = el.firstChild;
    if (!t || el.classList.contains('pic')) return;
    let s = 17;
    t.style.fontSize = s + 'px';
    while (s > 7 && (t.scrollHeight > t.clientHeight + 1 || t.scrollWidth > t.clientWidth + 1)) {
      s -= 1;
      t.style.fontSize = s + 'px';
    }
  }
  function place(b) {
    const el = els.get(b.id);
    if (!el) return;
    el.style.left = b.x + 'px';
    el.style.top = b.y + 'px';
    el.style.width = b.w + 'px';
    el.style.height = b.h + 'px';
  }
  function customPal(h) {
    const n = parseInt(h.slice(1), 16),
      r = (n >> 16) & 255,
      g = (n >> 8) & 255,
      bl = n & 255,
      lum = (0.299 * r + 0.587 * g + 0.114 * bl) / 255;
    return { fill: h, stroke: lum > 0.93 ? '#E3E6E9' : h, text: lum > 0.6 ? '#403926' : '#FFFFFF' };
  }
  let orderKey = '';
  function sync() {
    const seen = new Set();
    for (const b of S.boxes) {
      seen.add(b.id);
      let el = els.get(b.id);
      if (!el) {
        el = mkBox(b);
        els.set(b.id, el);
        world.appendChild(el);
      }
      const p = b.fc ? customPal(b.fc) : pal(b.c);
      if (b.img) {
        el.classList.add('pic');
        const im = el.querySelector('img');
        if (im && im.getAttribute('src') !== b.img) im.src = b.img;
      }
      el.style.setProperty('--fill', p.fill);
      el.style.setProperty('--stroke', p.stroke);
      el.style.setProperty('--txt', p.text);
      place(b);
      el.classList.toggle('sel', !!sel && sel.type === 'box' && sel.id === b.id);
      el.classList.toggle('msel', multi.has(b.id));
      const t = el.firstChild;
      if (editing !== b.id && t.textContent !== b.text) t.textContent = b.text;
      fit(el);
    }
    for (const [id, el] of els)
      if (!seen.has(id)) {
        el.remove();
        els.delete(id);
      }
    const ok = S.boxes.map((b) => b.id).join();
    if (ok !== orderKey) {
      orderKey = ok;
      if (!editing)
        S.boxes.forEach((b) => {
          const e = els.get(b.id);
          if (e) world.appendChild(e);
        });
    }
    drawLines();
    ui();
  }
  function anchors(A, B) {
    const ax = A.x + A.w / 2,
      ay = A.y + A.h / 2,
      bx = B.x + B.w / 2,
      by = B.y + B.h / 2,
      dx = bx - ax,
      dy = by - ay;
    if (Math.abs(dx) / (A.w + B.w) > Math.abs(dy) / (A.h + B.h))
      return dx > 0
        ? [
            { x: A.x + A.w, y: ay },
            { x: B.x, y: by },
          ]
        : [
            { x: A.x, y: ay },
            { x: B.x + B.w, y: by },
          ];
    return dy > 0
      ? [
          { x: ax, y: A.y + A.h },
          { x: bx, y: B.y },
        ]
      : [
          { x: ax, y: A.y },
          { x: bx, y: B.y + B.h },
        ];
  }
  function drawLines() {
    let h = '';
    for (const l of S.lines) {
      const A = getBox(l.a),
        B = getBox(l.b);
      if (!A || !B) continue;
      const [p1, p2] = anchors(A, B),
        col = pal(l.c).line,
        on = sel && sel.type === 'line' && sel.id === l.id;
      const ang = Math.atan2(p2.y - p1.y, p2.x - p1.x),
        L = 11,
        W = 5.5,
        c = Math.cos(ang),
        s = Math.sin(ang);
      const bx = p2.x - L * c,
        by = p2.y - L * s,
        end = l.arrow === false ? p2 : { x: bx, y: by };
      const d = 'M' + p1.x + ' ' + p1.y + 'L' + end.x + ' ' + end.y;
      if (on)
        h +=
          '<path d="' +
          d +
          '" stroke="rgba(255,206,0,.45)" stroke-width="9" stroke-linecap="round" fill="none"/>';
      h += '<path d="' + d + '" stroke="' + col + '" stroke-width="2" stroke-linecap="round" fill="none"/>';
      if (l.arrow !== false)
        h +=
          '<path d="M' +
          p2.x +
          ' ' +
          p2.y +
          'L' +
          (bx + W * s) +
          ' ' +
          (by - W * c) +
          'L' +
          (bx - W * s) +
          ' ' +
          (by + W * c) +
          'Z" fill="' +
          col +
          '" stroke="' +
          col +
          '" stroke-width="1" stroke-linejoin="round"/>';
      h +=
        '<path class="hit" data-line="' +
        l.id +
        '" d="M' +
        p1.x +
        ' ' +
        p1.y +
        'L' +
        p2.x +
        ' ' +
        p2.y +
        '"/>';
    }
    svg.innerHTML = h + guideSvg;
  }
  function applyView() {
    world.style.transform = 'translate(' + view.x + 'px,' + view.y + 'px) scale(' + view.z + ')';
    stage.style.backgroundSize = 24 * view.z + 'px ' + 24 * view.z + 'px';
    stage.style.backgroundPosition = view.x + 'px ' + view.y + 'px';
  }
  function ui() {
    $('#hint').style.display = S.boxes.length ? 'none' : 'block';
    const ids0 = selIds(),
      active = ids0.length
        ? (getBox(ids0[0]) || {}).c
        : sel && sel.type === 'line'
          ? (getLine(sel.id) || {}).c
          : cur;
    document
      .querySelectorAll('#sw button')
      .forEach((b, i) => b.classList.toggle('cur', i === (active | 0) % PALETTE.length));
    const ln = sel && sel.type === 'line' ? getLine(sel.id) : null;
    $('#arrow').disabled = !ln;
    $('#arrow').classList.toggle('on', !!ln && ln.arrow !== false);
    $('#colorbtn .cdot').style.background = pal(active).fill;
    $('#del').disabled = !(sel || multi.size);
    $('#undo').disabled = !hist.length;
    $('#redo').disabled = !redo.length;
  }
  function select(type, id) {
    multi = new Set();
    sel = type ? { type, id } : null;
    sync();
  }
  const selIds = () => (multi.size > 1 ? [...multi] : sel && sel.type === 'box' ? [sel.id] : []);
  function setSel(ids) {
    if (ids.length > 1) {
      multi = new Set(ids);
      sel = null;
    } else {
      multi = new Set();
      sel = ids.length ? { type: 'box', id: ids[0] } : null;
    }
  }

  /* ---------- editing text ---------- */
  function startEdit(id) {
    if (getBox(id) && getBox(id).img) return;
    if (editing === id) return;
    endEdit();
    const b = getBox(id),
      el = els.get(id);
    if (!b || !el) return;
    editing = id;
    editPre = copyScene();
    el.classList.add('editing');
    const t = el.firstChild;
    try {
      t.contentEditable = 'plaintext-only';
    } catch (e) {}
    if (t.contentEditable !== 'plaintext-only') t.contentEditable = 'true';
    t.focus();
    const r = document.createRange();
    r.selectNodeContents(t);
    r.collapse(false);
    const s = getSelection();
    s.removeAllRanges();
    s.addRange(r);
    sync();
  }
  world.addEventListener('input', (e) => {
    const el = e.target.closest && e.target.closest('.box');
    if (el) {
      fit(el);
      save();
    }
  });
  function endEdit() {
    if (!editing) return;
    const id = editing;
    editing = null;
    const el = els.get(id),
      b = getBox(id);
    if (el) {
      const t = el.firstChild,
        txt = t.innerText.replace(/\n+$/, '');
      t.contentEditable = 'false';
      el.classList.remove('editing');
      t.blur();
      getSelection().removeAllRanges();
      if (b && txt !== b.text) {
        hist.push(editPre);
        if (hist.length > 100) hist.shift();
        redo = [];
        b.text = txt;
      }
      t.textContent = b ? b.text : '';
    }
    sync();
    save();
  }

  /* ---------- actions ---------- */
  function addBox(cx, cy) {
    snap();
    let x = sn(cx - 84),
      y = sn(cy - 40);
    while (S.boxes.some((o) => o.x === x && o.y === y)) {
      x += 24;
      y += 24;
    }
    const b = { id: nid('b'), x, y, w: 168, h: 80, text: '', c: cur };
    S.boxes.push(b);
    multi = new Set();
    sel = { type: 'box', id: b.id };
    sync();
    save();
    startEdit(b.id);
    return b;
  }
  function addLine(a, b) {
    if (S.lines.some((l) => (l.a === a && l.b === b) || (l.a === b && l.b === a))) return;
    snap();
    const l = { id: nid('l'), a, b, c: 0, arrow: true };
    S.lines.push(l);
    multi = new Set();
    sel = { type: 'line', id: l.id };
    sync();
    save();
  }
  function del() {
    if (!sel && multi.size < 2) return;
    endEdit();
    snap();
    const ids = selIds();
    if (ids.length) {
      const s = new Set(ids);
      S.boxes = S.boxes.filter((b) => !s.has(b.id));
      S.lines = S.lines.filter((l) => !s.has(l.a) && !s.has(l.b));
    } else S.lines = S.lines.filter((l) => l.id !== sel.id);
    sel = null;
    multi = new Set();
    sync();
    save();
  }
  function snapshotSel() {
    const ids = selIds();
    if (!ids.length) return null;
    const set = new Set(ids);
    return {
      boxes: S.boxes
        .filter((b) => set.has(b.id))
        .map((b) => ({
          id: b.id,
          x: b.x,
          y: b.y,
          w: b.w,
          h: b.h,
          text: b.text,
          c: b.c,
          img: b.img,
          fc: b.fc,
        })),
      lines: S.lines
        .filter((l) => set.has(l.a) && set.has(l.b))
        .map((l) => ({ a: l.a, b: l.b, c: l.c, arrow: l.arrow })),
    };
  }
  function pasteData(d, off) {
    snap();
    const map = Object.create(null),
      made = [];
    for (const o of d.boxes) {
      const b = { id: nid('b'), x: o.x + off, y: o.y + off, w: o.w, h: o.h, text: o.text, c: o.c };
      if (o.img) b.img = o.img;
      if (o.fc) b.fc = o.fc;
      map[o.id] = b.id;
      S.boxes.push(b);
      made.push(b.id);
    }
    for (const l of d.lines) S.lines.push({ id: nid('l'), a: map[l.a], b: map[l.b], c: l.c, arrow: l.arrow });
    setSel(made);
    sync();
    save();
  }
  function dup() {
    const d = snapshotSel();
    if (d) pasteData(d, 24);
  }
  function doUndo() {
    endEdit();
    if (!hist.length) return;
    redo.push(copyScene());
    S = hist.pop();
    fixSel();
    sync();
    save();
  }
  function doRedo() {
    endEdit();
    if (!redo.length) return;
    hist.push(copyScene());
    S = redo.pop();
    fixSel();
    sync();
    save();
  }
  function fixSel() {
    if (sel && !(sel.type === 'box' ? getBox(sel.id) : getLine(sel.id))) sel = null;
    multi = new Set([...multi].filter((id) => getBox(id)));
    if (multi.size === 1) {
      const only = [...multi][0];
      multi = new Set();
      sel = { type: 'box', id: only };
    }
  }
  function center() {
    const r = stage.getBoundingClientRect();
    return { x: (r.width / 2 - view.x) / view.z, y: (r.height / 2 - view.y) / view.z };
  }
  function zoomAt(f, cx, cy) {
    const nz = Math.max(0.25, Math.min(2.5, view.z * f)),
      k = nz / view.z;
    view.x = cx - (cx - view.x) * k;
    view.y = cy - (cy - view.y) * k;
    view.z = nz;
    applyView();
    save();
  }

  /* ---------- pointer interactions (window listeners keep click/dblclick targets intact) ---------- */
  function track(onMove, onUp) {
    dragging = true;
    const mv = (e) => onMove(e),
      up = (e) => {
        window.removeEventListener('pointermove', mv);
        window.removeEventListener('pointerup', up);
        window.removeEventListener('pointercancel', up);
        dragging = false;
        onUp && onUp(e);
      };
    window.addEventListener('pointermove', mv);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  }
  /* ---------- alignment guides (orange dotted, like the deck's leader lines) ---------- */
  const seg = (x1, y1, x2, y2) =>
    '<path d="M' +
    x1 +
    ' ' +
    y1 +
    'L' +
    x2 +
    ' ' +
    y2 +
    '" stroke="#e2652f" stroke-width="1.5" stroke-dasharray="2 5" stroke-linecap="round" fill="none"/>';
  const edgesX = (o) => [o.x, o.x + o.w / 2, o.x + o.w],
    edgesY = (o) => [o.y, o.y + o.h / 2, o.y + o.h];
  function alignDelta(g, excl) {
    const T = 6 / view.z;
    let bx = null,
      by = null;
    const xs = edgesX(g),
      ys = edgesY(g);
    for (const o of S.boxes) {
      if (excl.has(o.id)) continue;
      for (const a of xs)
        for (const c of edgesX(o)) {
          const d = c - a;
          if (Math.abs(d) <= T && (bx === null || Math.abs(d) < Math.abs(bx))) bx = d;
        }
      for (const a of ys)
        for (const c of edgesY(o)) {
          const d = c - a;
          if (Math.abs(d) <= T && (by === null || Math.abs(d) < Math.abs(by))) by = d;
        }
    }
    return { dx: bx, dy: by };
  }
  function guidesFor(g, excl) {
    let s = '';
    for (const o of S.boxes) {
      if (excl.has(o.id)) continue;
      const y1 = Math.min(g.y, o.y),
        y2 = Math.max(g.y + g.h, o.y + o.h),
        x1 = Math.min(g.x, o.x),
        x2 = Math.max(g.x + g.w, o.x + o.w);
      for (const a of edgesX(g)) for (const c of edgesX(o)) if (Math.abs(a - c) < 0.5) s += seg(c, y1, c, y2);
      for (const a of edgesY(g)) for (const c of edgesY(o)) if (Math.abs(a - c) < 0.5) s += seg(x1, c, x2, c);
    }
    return s;
  }
  /* equal-spacing detection: snap when the gap to a neighbor matches the gap between two other boxes */
  function spacingCands(g, excl, ax) {
    const p = ax === 'x' ? 'x' : 'y',
      s = ax === 'x' ? 'w' : 'h',
      cp = ax === 'x' ? 'y' : 'x',
      cs = ax === 'x' ? 'h' : 'w';
    const os = S.boxes.filter((o) => !excl.has(o.id) && o[cp] < g[cp] + g[cs] && o[cp] + o[cs] > g[cp]);
    const before = os.filter((o) => o[p] + o[s] <= g[p]).sort((a, b) => b[p] + b[s] - (a[p] + a[s]));
    const after = os.filter((o) => o[p] >= g[p] + g[s]).sort((a, b) => a[p] - b[p]);
    const c = [];
    if (before[0] && after[0]) {
      const L = before[0],
        R = after[0];
      if (R[p] - (L[p] + L[s]) > g[s])
        c.push({
          t: (L[p] + L[s] + R[p] - g[s]) / 2,
          gaps: [
            [L, 'g'],
            ['g', R],
          ],
        });
    }
    if (before[1]) {
      const B = before[0],
        A = before[1],
        gap = B[p] - (A[p] + A[s]);
      if (gap > 0)
        c.push({
          t: B[p] + B[s] + gap,
          gaps: [
            [A, B],
            [B, 'g'],
          ],
        });
    }
    if (after[1]) {
      const B = after[0],
        C = after[1],
        gap = C[p] - (B[p] + B[s]);
      if (gap > 0)
        c.push({
          t: B[p] - gap - g[s],
          gaps: [
            ['g', B],
            [B, C],
          ],
        });
    }
    return c;
  }
  function spacingDelta(g, excl) {
    const T = 6 / view.z,
      r = { dx: null, dy: null };
    for (const ax of ['x', 'y']) {
      let best = null;
      for (const c of spacingCands(g, excl, ax)) {
        const d = c.t - g[ax];
        if (Math.abs(d) <= T && (best === null || Math.abs(d) < Math.abs(best))) best = d;
      }
      if (best !== null) r[ax === 'x' ? 'dx' : 'dy'] = best;
    }
    return r;
  }
  function spacingGuides(g, excl) {
    let s = '';
    for (const ax of ['x', 'y']) {
      const p = ax,
        sz = ax === 'x' ? 'w' : 'h',
        cp = ax === 'x' ? 'y' : 'x',
        cs = ax === 'x' ? 'h' : 'w';
      for (const c of spacingCands(g, excl, ax)) {
        if (Math.abs(c.t - g[p]) >= 0.5) continue;
        for (const [P0, Q0] of c.gaps) {
          const P = P0 === 'g' ? g : P0,
            Q = Q0 === 'g' ? g : Q0,
            from = P[p] + P[sz],
            to = Q[p],
            lo = Math.max(P[cp], Q[cp]),
            hi = Math.min(P[cp] + P[cs], Q[cp] + Q[cs]);
          const m = hi > lo ? (lo + hi) / 2 : g[cp] + g[cs] / 2,
            k = 5;
          const main = ax === 'x' ? seg(from, m, to, m) : seg(m, from, m, to);
          const tick = (v) => (ax === 'x' ? seg(v, m - k, v, m + k) : seg(m - k, v, m + k, v));
          const mid = (from + to) / 2,
            lab = Math.round(to - from);
          const tx = ax === 'x' ? mid : m + 8,
            ty = ax === 'x' ? m - 8 : mid;
          s +=
            main.replace('stroke-dasharray="2 5"', 'stroke-dasharray="none"') +
            tick(from).replace('stroke-dasharray="2 5"', 'stroke-dasharray="none"') +
            tick(to).replace('stroke-dasharray="2 5"', 'stroke-dasharray="none"') +
            '<text x="' +
            tx +
            '" y="' +
            ty +
            '" font-size="' +
            11 / view.z +
            '" fill="#e2652f" text-anchor="' +
            (ax === 'x' ? 'middle' : 'start') +
            '" font-family="Google Sans,sans-serif">' +
            lab +
            '</text>';
        }
      }
    }
    return s;
  }
  function startDrag(e, b) {
    const ids = multi.has(b.id) ? [...multi] : [b.id],
      set = new Set(ids);
    const items = ids
      .map((id) => getBox(id))
      .filter(Boolean)
      .map((o) => ({ o, x: o.x, y: o.y }));
    const minX = Math.min(...items.map((i) => i.x)),
      minY = Math.min(...items.map((i) => i.y));
    const gw = Math.max(...items.map((i) => i.x + i.o.w)) - minX,
      gh = Math.max(...items.map((i) => i.y + i.o.h)) - minY;
    const p0 = toWorld(e);
    let moved = false;
    track(
      (ev) => {
        const p = toWorld(ev),
          dx = p.x - p0.x,
          dy = p.y - p0.y;
        if (!moved) {
          if (Math.hypot(dx, dy) * view.z < 3) return;
          moved = true;
          snap();
        }
        let gx = minX + dx,
          gy = minY + dy,
          hx = false,
          hy = false;
        if (!ev.altKey) {
          const a = alignDelta({ x: gx, y: gy, w: gw, h: gh }, set);
          if (a.dx !== null) {
            gx += a.dx;
            hx = true;
          }
          if (a.dy !== null) {
            gy += a.dy;
            hy = true;
          }
          const sp = spacingDelta({ x: gx, y: gy, w: gw, h: gh }, set);
          if (!hx && sp.dx !== null) {
            gx += sp.dx;
            hx = true;
          }
          if (!hy && sp.dy !== null) {
            gy += sp.dy;
            hy = true;
          }
        }
        if (!hx) gx = sn(gx);
        if (!hy) gy = sn(gy);
        const ddx = gx - minX,
          ddy = gy - minY;
        items.forEach((i) => {
          i.o.x = i.x + ddx;
          i.o.y = i.y + ddy;
          place(i.o);
        });
        const fg = { x: gx, y: gy, w: gw, h: gh };
        guideSvg = ev.altKey ? '' : guidesFor(fg, set) + spacingGuides(fg, set);
        drawLines();
      },
      () => {
        guideSvg = '';
        drawLines();
        if (moved) {
          ui();
          save();
        } else if (multi.has(b.id) && !e.shiftKey) {
          setSel([b.id]);
          sync();
        }
      },
    );
  }
  function startMarquee(e) {
    const r0 = stage.getBoundingClientRect(),
      base = e.shiftKey ? selIds() : [],
      x0 = e.clientX,
      y0 = e.clientY;
    let moved = false;
    const m = document.createElement('div');
    m.id = 'marq';
    stage.appendChild(m);
    track(
      (ev) => {
        const dx = ev.clientX - x0,
          dy = ev.clientY - y0;
        if (!moved && Math.hypot(dx, dy) < 4) return;
        moved = true;
        const l = Math.min(x0, ev.clientX) - r0.left,
          tp = Math.min(y0, ev.clientY) - r0.top,
          w = Math.abs(dx),
          h = Math.abs(dy);
        m.style.left = l + 'px';
        m.style.top = tp + 'px';
        m.style.width = w + 'px';
        m.style.height = h + 'px';
        m.style.display = 'block';
        const wx1 = (l - view.x) / view.z,
          wy1 = (tp - view.y) / view.z,
          wx2 = wx1 + w / view.z,
          wy2 = wy1 + h / view.z;
        const hit = S.boxes
          .filter((b) => b.x < wx2 && b.x + b.w > wx1 && b.y < wy2 && b.y + b.h > wy1)
          .map((b) => b.id);
        setSel([...new Set([...base, ...hit])]);
        sync();
      },
      () => m.remove(),
    );
  }
  function startResize(e, b, k) {
    const p0 = toWorld(e),
      o = { x: b.x, y: b.y, w: b.w, h: b.h },
      me = new Set([b.id]);
    let moved = false;
    const near = (v, list) => {
      const T = 6 / view.z;
      let best = null;
      for (const c of list)
        if (Math.abs(c - v) <= T && (best === null || Math.abs(c - v) < Math.abs(best - v))) best = c;
      return best;
    };
    track(
      (ev) => {
        const p = toWorld(ev),
          dx = p.x - p0.x,
          dy = p.y - p0.y;
        if (!moved) {
          if (Math.hypot(dx, dy) * view.z < 2) return;
          moved = true;
          snap();
        }
        const others = S.boxes.filter((q) => q.id !== b.id),
          free = ev.altKey;
        const hasE = k.includes('e'),
          hasW = k.includes('w'),
          hasS = k.includes('s'),
          hasN = k.includes('n');
        let w = o.w,
          h = o.h;
        if (hasE || hasW) {
          let ex = hasE ? o.x + o.w + dx : o.x + dx;
          const hit = free ? null : near(ex, others.flatMap(edgesX));
          if (hit !== null) ex = hit;
          w = hasE ? ex - o.x : o.x + o.w - ex;
          if (hit === null) w = sn(w);
        }
        if (hasS || hasN) {
          let ey = hasS ? o.y + o.h + dy : o.y + dy;
          const hit = free ? null : near(ey, others.flatMap(edgesY));
          if (hit !== null) ey = hit;
          h = hasS ? ey - o.y : o.y + o.h - ey;
          if (hit === null) h = sn(h);
        }
        w = Math.max(64, w);
        h = Math.max(40, h);
        b.w = w;
        b.h = h;
        b.x = hasW ? o.x + o.w - w : o.x;
        b.y = hasN ? o.y + o.h - h : o.y;
        guideSvg = free ? '' : guidesFor(b, me);
        place(b);
        drawLines();
      },
      () => {
        guideSvg = '';
        drawLines();
        if (moved) {
          ui();
          save();
        }
      },
    );
  }
  function startConnect(e, b, side) {
    const pt = {
      t: { x: b.x + b.w / 2, y: b.y },
      b: { x: b.x + b.w / 2, y: b.y + b.h },
      l: { x: b.x, y: b.y + b.h / 2 },
      r: { x: b.x + b.w, y: b.y + b.h / 2 },
    }[side];
    const tmp = document.createElementNS(NS, 'line');
    tmp.setAttribute('class', 'tmp');
    tmp.setAttribute('x1', pt.x);
    tmp.setAttribute('y1', pt.y);
    tmp.setAttribute('x2', pt.x);
    tmp.setAttribute('y2', pt.y);
    svg.appendChild(tmp);
    track(
      (ev) => {
        const p = toWorld(ev);
        tmp.setAttribute('x2', p.x);
        tmp.setAttribute('y2', p.y);
      },
      (ev) => {
        tmp.remove();
        const p = toWorld(ev),
          hit = document.elementFromPoint(ev.clientX, ev.clientY),
          tb = hit && hit.closest && hit.closest('.box');
        if (tb) {
          if (tb.dataset.id !== b.id) addLine(b.id, tb.dataset.id);
        } else if (Math.hypot(p.x - pt.x, p.y - pt.y) * view.z > 28) {
          snap();
          const nb = { id: nid('b'), x: sn(p.x - 84), y: sn(p.y - 40), w: 168, h: 80, text: '', c: cur };
          S.boxes.push(nb);
          S.lines.push({ id: nid('l'), a: b.id, b: nb.id, c: 0, arrow: true });
          multi = new Set();
          sel = { type: 'box', id: nb.id };
          sync();
          save();
          startEdit(nb.id);
        }
      },
    );
  }
  stage.addEventListener('pointerdown', (e) => {
    if (e.button > 0) return;
    const t = e.target,
      boxEl = t.closest('.box');
    if (boxEl) {
      const id = boxEl.dataset.id,
        b = getBox(id);
      if (!b) return;
      if (editing === id && t.closest('.txt')) return;
      if (editing) endEdit();
      e.preventDefault();
      const rh = t.closest('.rh'),
        dt = t.closest('.dt');
      if (e.shiftKey && !rh && !dt) {
        const s = new Set(selIds());
        s.has(id) ? s.delete(id) : s.add(id);
        setSel([...s]);
        sync();
        return;
      }
      if (multi.has(id) && !rh && !dt) return startDrag(e, b);
      setSel([id]);
      sync();
      if (rh) return startResize(e, b, rh.dataset.h);
      if (dt) return startConnect(e, b, dt.dataset.d);
      return startDrag(e, b);
    }
    endEdit();
    const hit = t.closest('[data-line]');
    if (hit) {
      select('line', hit.dataset.line);
      return;
    }
    if (!e.shiftKey) {
      setSel([]);
      sync();
    }
    startMarquee(e);
  });
  stage.addEventListener('dblclick', (e) => {
    const t = e.target;
    if (t.closest('.rh,.dt')) return;
    const boxEl = t.closest('.box');
    if (boxEl) {
      startEdit(boxEl.dataset.id);
      return;
    }
    if (t.closest('[data-line]')) return;
    const p = toWorld(e);
    addBox(p.x, p.y);
  });
  stage.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault();
      if (e.ctrlKey || e.metaKey) {
        const r = stage.getBoundingClientRect();
        zoomAt(Math.exp(-e.deltaY * 0.01), e.clientX - r.left, e.clientY - r.top);
      } else {
        view.x -= e.deltaX;
        view.y -= e.deltaY;
        applyView();
        save();
      }
    },
    { passive: false },
  );

  /* ---------- toolbar ---------- */
  const menu = $('#sw'),
    cb = $('#colorbtn');
  const MENUS = [[menu, cb]];
  const anyOpen = () => MENUS.some(([m]) => !m.hidden);
  function openMenu(o, m, b) {
    for (const [mm, bb] of MENUS) {
      mm.hidden = true;
      bb.setAttribute('aria-expanded', 'false');
    }
    if (!o || !m) return;
    m.hidden = false;
    b.setAttribute('aria-expanded', 'true');
    const r = b.getBoundingClientRect();
    m.style.left =
      Math.max(8, Math.min(innerWidth - m.offsetWidth - 8, r.left + r.width / 2 - m.offsetWidth / 2)) + 'px';
    m.style.top = r.bottom + 6 + 'px';
  }
  cb.addEventListener('click', () => openMenu(menu.hidden, menu, cb));
  document.addEventListener(
    'pointerdown',
    (e) => {
      if (anyOpen() && !MENUS.some(([m, b]) => m.contains(e.target) || b.contains(e.target))) openMenu(false);
    },
    true,
  );
  PALETTE.forEach((p, i) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.title = p.n;
    b.setAttribute('aria-label', p.n);
    b.style.background = p.fill;
    b.style.borderColor = p.stroke;
    b.addEventListener('mousedown', (e) => e.preventDefault());
    b.addEventListener('click', () => {
      cur = i;
      const ids = selIds();
      if (ids.length) {
        snap();
        ids.forEach((id) => {
          const o = getBox(id);
          if (o) {
            o.c = i;
            delete o.fc;
          }
        });
      } else if (sel && sel.type === 'line') {
        snap();
        const l = getLine(sel.id);
        if (l) l.c = i;
      }
      sync();
      save();
      openMenu(false);
    });
    $('#sw').appendChild(b);
  });

  {
    /* custom color picker */
    const cbn = document.createElement('button');
    cbn.type = 'button';
    cbn.className = 'cust';
    cbn.title = 'Custom color';
    cbn.setAttribute('aria-label', 'Custom color');
    const inp = document.createElement('input');
    inp.type = 'color';
    inp.value = '#FFFFFF';
    let started = false;
    cbn.addEventListener('mousedown', (e) => e.preventDefault());
    cbn.addEventListener('click', () => {
      started = false;
      const ids = selIds();
      const b = ids.length && getBox(ids[0]);
      inp.value = b && b.fc ? b.fc : pal(b ? b.c : cur).fill;
      inp.click();
    });
    inp.addEventListener('input', () => {
      const ids = selIds();
      if (!ids.length) return;
      if (!started) {
        snap();
        started = true;
      }
      ids.forEach((id) => {
        const o = getBox(id);
        if (o) o.fc = inp.value.toUpperCase();
      });
      sync();
      save();
    });
    $('#sw').appendChild(cbn);
    $('#sw').appendChild(inp);
  }
  /* right-click menu */
  const ctx = $('#ctx');
  function ctxClose() {
    ctx.hidden = true;
  }
  function reorder(front) {
    const ids = new Set(selIds());
    if (!ids.size) return;
    snap();
    const pick = S.boxes.filter((b) => ids.has(b.id)),
      rest = S.boxes.filter((b) => !ids.has(b.id));
    S.boxes = front ? rest.concat(pick) : pick.concat(rest);
    sync();
    save();
  }
  function ctxOpen(e, onBox) {
    e.preventDefault();
    endEdit();
    const items = onBox
      ? [
          ['Bring to front', 'Cmd+]', () => reorder(true)],
          ['Send to back', 'Cmd+[', () => reorder(false)],
          null,
          ['Duplicate', 'Cmd+D', dup],
          [
            'Copy',
            'Cmd+C',
            () => {
              clip = snapshotSel();
              pasteN = 0;
              clipFresh = true;
              try {
                navigator.clipboard.writeText(clip.boxes.map((b) => b.text).join('\n')).catch(() => {});
              } catch (er) {}
            },
          ],
          null,
          ['Delete', 'Del', del],
        ]
      : [
          [
            'Add box here',
            '',
            () => {
              const w = toWorld(e);
              addBox(w.x, w.y);
            },
          ],
          [
            'Select all',
            'Cmd+A',
            () => {
              setSel(S.boxes.map((b) => b.id));
              sync();
            },
          ],
        ];
    ctx.innerHTML = '';
    for (const it of items) {
      if (!it) {
        ctx.appendChild(document.createElement('hr'));
        continue;
      }
      const b = document.createElement('button');
      b.type = 'button';
      b.setAttribute('role', 'menuitem');
      b.innerHTML = '<b style="font-weight:450"></b><span></span>';
      b.firstChild.textContent = it[0];
      b.lastChild.textContent = it[1];
      b.addEventListener('click', () => {
        ctxClose();
        it[2]();
      });
      ctx.appendChild(b);
    }
    ctx.hidden = false;
    ctx.style.left = Math.min(e.clientX, innerWidth - ctx.offsetWidth - 8) + 'px';
    ctx.style.top = Math.min(e.clientY, innerHeight - ctx.offsetHeight - 8) + 'px';
  }
  stage.addEventListener('contextmenu', (e) => {
    const be = e.target.closest && e.target.closest('.box');
    if (be) {
      const id = be.dataset.id;
      if (!selIds().includes(id)) {
        setSel([id]);
        sync();
      }
      ctxOpen(e, true);
    } else ctxOpen(e, false);
  });
  document.addEventListener(
    'pointerdown',
    (e) => {
      if (!ctx.hidden && !ctx.contains(e.target)) ctxClose();
    },
    true,
  );
  window.addEventListener('blur', ctxClose);
  $('#add').addEventListener('click', () => {
    endEdit();
    const c = center();
    addBox(c.x, c.y);
  });
  $('#del').addEventListener('click', del);
  $('#undo').addEventListener('click', doUndo);
  $('#redo').addEventListener('click', doRedo);
  $('#arrow').addEventListener('click', () => {
    if (sel && sel.type === 'line') {
      const l = getLine(sel.id);
      if (l) {
        snap();
        l.arrow = l.arrow === false;
        sync();
        save();
      }
    }
  });
  const sc = () => {
    const r = stage.getBoundingClientRect();
    return [r.width / 2, r.height / 2];
  };
  $('#zin').addEventListener('click', () => zoomAt(1.2, ...sc()));
  $('#zout').addEventListener('click', () => zoomAt(1 / 1.2, ...sc()));

  /* ---------- keyboard ---------- */
  const titleEl = $('#title');
  titleEl.textContent = title;
  document.title = title;
  titleEl.addEventListener('input', () => {
    title = titleEl.textContent.replace(/\n/g, ' ');
    document.title = title.trim() || DEFAULT_TITLE;
    post('titleChanged', { title: document.title });
    save();
  });
  titleEl.addEventListener('blur', () => {
    title = titleEl.textContent.replace(/\s+/g, ' ').trim() || DEFAULT_TITLE;
    titleEl.textContent = title;
    document.title = title;
    rename = title;
    save();
  });
  titleEl.addEventListener('focus', () => {
    endEdit();
    const r = document.createRange();
    r.selectNodeContents(titleEl);
    const s = getSelection();
    s.removeAllRanges();
    s.addRange(r);
  });
  document.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey,
      k = e.key;
    if (k === 'Escape' && anyOpen()) {
      openMenu(false);
      return;
    }
    if (e.target === titleEl) {
      if (k === 'Enter' || k === 'Escape') {
        e.preventDefault();
        titleEl.blur();
      }
      return;
    }
    if (editing) {
      if (k === 'Escape' || (mod && k === 'Enter')) {
        e.preventDefault();
        endEdit();
      }
      return;
    }
    if (mod && k.toLowerCase() === 'z') {
      e.preventDefault();
      e.shiftKey ? doRedo() : doUndo();
      return;
    }
    if (mod && k.toLowerCase() === 'y') {
      e.preventDefault();
      doRedo();
      return;
    }
    if (mod && (k === ']' || k === '[') && selIds().length) {
      e.preventDefault();
      reorder(k === ']');
      return;
    }
    if (mod && k.toLowerCase() === 'd') {
      e.preventDefault();
      dup();
      return;
    }
    if (mod && k.toLowerCase() === 'a') {
      e.preventDefault();
      setSel(S.boxes.map((b) => b.id));
      sync();
      return;
    }
    if (mod && (k.toLowerCase() === 'c' || k.toLowerCase() === 'x') && selIds().length) {
      e.preventDefault();
      clip = snapshotSel();
      pasteN = 0;
      clipFresh = true;
      try {
        navigator.clipboard.writeText(clip.boxes.map((b) => b.text).join('\n')).catch(() => {});
      } catch (er) {}
      if (k.toLowerCase() === 'x') del();
      return;
    }
    if (mod && k.toLowerCase() === 'v' && clip && clipFresh) {
      e.preventDefault();
      pasteN++;
      pasteData(clip, 24 * pasteN);
      return;
    }
    if (k === 'Delete' || k === 'Backspace') {
      if (sel || multi.size) {
        e.preventDefault();
        del();
      }
      return;
    }
    if (k === 'Escape') {
      if (!ctx.hidden) {
        ctxClose();
        return;
      }
      select(null);
      return;
    }
    if (k === 'Enter' && sel && sel.type === 'box') {
      e.preventDefault();
      startEdit(sel.id);
      return;
    }
    if (selIds().length && k.startsWith('Arrow')) {
      e.preventDefault();
      snap();
      const st = e.shiftKey ? 32 : 8;
      selIds().forEach((id) => {
        const b = getBox(id);
        if (!b) return;
        if (k === 'ArrowLeft') b.x -= st;
        if (k === 'ArrowRight') b.x += st;
        if (k === 'ArrowUp') b.y -= st;
        if (k === 'ArrowDown') b.y += st;
      });
      sync();
      save();
    }
  });

  /* Paste images: scaled to 1400px, embedded in this board. */
  function loadImg(file) {
    return new Promise((res, rej) => {
      const u = URL.createObjectURL(file),
        im = new Image();
      im.onload = () => {
        URL.revokeObjectURL(u);
        res(im);
      };
      im.onerror = (e) => {
        URL.revokeObjectURL(u);
        rej(e);
      };
      im.src = u;
    });
  }
  async function addImage(file, off, position) {
    try {
      const im = await loadImg(file),
        k = Math.min(1, 1400 / Math.max(im.naturalWidth, im.naturalHeight)),
        W = Math.max(1, Math.round(im.naturalWidth * k)),
        H = Math.max(1, Math.round(im.naturalHeight * k));
      const cv = document.createElement('canvas');
      cv.width = W;
      cv.height = H;
      cv.getContext('2d').drawImage(im, 0, 0, W, H);
      const png = /png|gif|webp/.test(file.type),
        type = png ? 'image/png' : 'image/jpeg';
      const blob = await new Promise((r) => cv.toBlob(r, type, 0.88));
      const src = await new Promise((r) => {
        const fr = new FileReader();
        fr.onload = () => r(fr.result);
        fr.readAsDataURL(blob);
      });
      const dw = Math.min(W, 360),
        dh = Math.max(1, Math.round((H * dw) / W)),
        r = stage.getBoundingClientRect();
      const cx = ((position?.[0] ?? r.width / 2) - view.x) / view.z + off,
        cy = ((position ? position[1] - r.top : r.height / 2) - view.y) / view.z + off;
      snap();
      const b = {
        id: nid('b'),
        x: sn(cx - dw / 2),
        y: sn(cy - dh / 2),
        w: dw,
        h: dh,
        text: '',
        c: 0,
        img: src,
      };
      S.boxes.push(b);
      multi = new Set();
      sel = { type: 'box', id: b.id };
      sync();
      save();
    } catch (e) {
      notice('Could not load this image.');
    }
  }
  let imgN = 0,
    clipFresh = false;
  document.addEventListener('copy', (e) => {
    if (editing || e.target === titleEl || !selIds().length) return;
    e.preventDefault();
    clip = snapshotSel();
    pasteN = 0;
    clipFresh = true;
    try {
      e.clipboardData.setData('text/plain', clip.boxes.map((b) => b.text).join('\n'));
    } catch (er) {}
  });
  document.addEventListener('cut', (e) => {
    if (editing || e.target === titleEl || !selIds().length) return;
    e.preventDefault();
    clip = snapshotSel();
    pasteN = 0;
    clipFresh = true;
    try {
      e.clipboardData.setData('text/plain', clip.boxes.map((b) => b.text).join('\n'));
    } catch (er) {}
    del();
  });
  document.addEventListener('paste', (e) => {
    if (editing || e.target === titleEl) return;
    const cd = e.clipboardData,
      fs = [...((cd && cd.files) || [])].filter((f) => /^image\//.test(f.type)),
      txt = cd ? cd.getData('text/plain') : '';
    const same = clip && txt && txt === clip.boxes.map((b) => b.text).join('\n');
    if (clip && (same || !fs.length)) {
      e.preventDefault();
      pasteN++;
      pasteData(clip, 24 * pasteN);
      return;
    }
    if (!fs.length) return;
    e.preventDefault();
    clipFresh = false;
    fs.forEach((f) => {
      addImage(f, 24 * (imgN++ % 6));
    });
  });
  window.addEventListener('blur', () => {
    clipFresh = false;
  });
  stage.addEventListener('dragover', (e) => {
    if ([...((e.dataTransfer && e.dataTransfer.types) || [])].includes('Files')) e.preventDefault();
  });
  stage.addEventListener('drop', (e) => {
    const fs = [...((e.dataTransfer && e.dataTransfer.files) || [])].filter((f) => /^image\//.test(f.type));
    if (!fs.length) return;
    e.preventDefault();
    fs.forEach((f) => {
      addImage(f, 24 * (imgN++ % 6));
    });
  });

  // Brainz owns file locking, conflict detection, recovery and atomic persistence.
  let boardId,
    baseHash,
    rename,
    dragging = false,
    dirty = false,
    revision = 0,
    flight = null,
    agentEnabled = false;
  let updatedAt = 0,
    pendingResult = null,
    conflict = null;
  const post = (type, fields = {}) => window.ipc.postMessage(JSON.stringify({ type, ...fields }));
  function notice(message) {
    $('#notice span').textContent = message;
    $('#notice').hidden = false;
  }
  $('#notice button').onclick = () => ($('#notice').hidden = true);
  function snapshot() {
    const boxes = S.boxes.map((b) =>
      b.id === editing ? { ...b, text: els.get(editing).firstChild.innerText.replace(/\n+$/, '') } : b,
    );
    return {
      format: 'brainz-whiteboard',
      version: 3,
      id: boardId,
      title: title.trim() || DEFAULT_TITLE,
      updatedAt,
      view,
      boxes,
      lines: S.lines,
    };
  }
  function save() {
    dirty = true;
    clearTimeout(saveT);
    saveT = setTimeout(flush, 200);
  }
  function flush() {
    clearTimeout(saveT);
    saveT = 0;
    if (!dirty || !boardId || flight) return;
    if (dragging) {
      save();
      return;
    }
    updatedAt = Math.max(updatedAt + 1, Date.now());
    if (conflict) {
      post('recover', { document: snapshot() });
      return;
    }
    dirty = false;
    flight = { revision: ++revision, rename, result: pendingResult };
    rename = null;
    pendingResult = null;
    post('save', { revision, document: snapshot(), baseHash });
  }
  window.addEventListener('blur', flush);
  window.addEventListener('pagehide', flush);
  function loadBoard(d) {
    S = { boxes: d?.boxes ?? [], lines: d?.lines ?? [] };
    view = d?.view ?? { x: 0, y: 0, z: 1 };
    updatedAt = d?.updatedAt ?? 0;
    title = d?.title || DEFAULT_TITLE;
    titleEl.textContent = document.title = title;
    hist = [];
    redo = [];
    setSel([]);
    editing = null;
    for (const el of els.values()) el.remove();
    els.clear();
    orderKey = '';
    applyView();
    sync();
    document.fonts.ready.then(sync);
    if (!d) {
      save();
      flush();
    }
  }
  function focusTarget(target) {
    if (!target) return;
    const b = getBox(target.object);
    if (!target.viewport && !b) return;
    endEdit();
    const [x, y, z] = target.viewport || [b.x + b.w / 2, b.y + b.h / 2, view.z];
    view.z = Math.max(0.25, Math.min(2.5, z));
    view.x = stage.clientWidth / 2 - x * view.z;
    view.y = stage.clientHeight / 2 - y * view.z;
    if (b) setSel([b.id]);
    applyView();
    sync();
    save();
  }
  function readable() {
    const { boxes, lines } = snapshot();
    const objects = boxes.map(({ id, img, x, y, w, h, text, c, fc }) => ({
      id,
      kind: img ? 'image' : 'shape',
      text,
      bounds: { x, y, width: w, height: h },
      color: fc || pal(c).fill,
      version: String(updatedAt),
    }));
    const connections = lines.map((l) => ({
      id: l.id,
      source: { objectId: l.a, marker: 'None' },
      target: { objectId: l.b, marker: l.arrow === false ? 'None' : 'Arrow' },
      color: pal(l.c).line,
    }));
    const inView = objects.filter(
      ({ bounds: b }) =>
        view.x + b.x * view.z < stage.clientWidth &&
        view.y + b.y * view.z < stage.clientHeight &&
        view.x + (b.x + b.width) * view.z > 0 &&
        view.y + (b.y + b.height) * view.z > 0,
    );
    return {
      format: 'brainz-canvas-context',
      version: 2,
      title,
      objects,
      connections,
      inView,
      selection: sel?.type === 'line' ? [sel.id] : selIds(),
      viewport: { ...view, zoom: view.z },
    };
  }
  async function screenshot(request) {
    const boxes = request.objectIds ? S.boxes.filter((b) => request.objectIds.includes(b.id)) : S.boxes;
    let bounds = request.bound || [
      -view.x / view.z,
      -view.y / view.z,
      stage.clientWidth / view.z,
      stage.clientHeight / view.z,
    ];
    if (request.objectIds) {
      if (!boxes.length) throw Error('No matching boxes');
      const x = Math.min(...boxes.map((b) => b.x)) - 24,
        y = Math.min(...boxes.map((b) => b.y)) - 24;
      bounds = [
        x,
        y,
        Math.max(...boxes.map((b) => b.x + b.w)) - x + 24,
        Math.max(...boxes.map((b) => b.y + b.h)) - y + 24,
      ];
    }
    const [x, y, w, h] = bounds,
      scale = Math.min(2, 2048 / Math.max(w, h));
    const cv = document.createElement('canvas');
    cv.width = Math.ceil(w * scale);
    cv.height = Math.ceil(h * scale);
    const ctx = cv.getContext('2d');
    ctx.fillStyle = 'white';
    ctx.fillRect(0, 0, cv.width, cv.height);
    ctx.scale(scale, scale);
    ctx.translate(-x, -y);
    for (const l of S.lines) {
      const [p, q] = anchors(getBox(l.a), getBox(l.b));
      ctx.strokeStyle = ctx.fillStyle = pal(l.c).line;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(p.x, p.y);
      ctx.lineTo(q.x, q.y);
      ctx.stroke();
      if (l.arrow !== false) {
        ctx.save();
        ctx.translate(q.x, q.y);
        ctx.rotate(Math.atan2(q.y - p.y, q.x - p.x));
        ctx.beginPath();
        ctx.moveTo(0, 0);
        ctx.lineTo(-11, 5);
        ctx.lineTo(-11, -5);
        ctx.fill();
        ctx.restore();
      }
    }
    for (const b of boxes) {
      const el = els.get(b.id);
      if (b.img) {
        const img = el.querySelector('img');
        await img.decode();
        ctx.drawImage(img, b.x, b.y, b.w, b.h);
        continue;
      }
      const p = b.fc ? customPal(b.fc) : pal(b.c);
      ctx.fillStyle = p.fill;
      ctx.strokeStyle = p.stroke;
      ctx.beginPath();
      ctx.roundRect(b.x, b.y, b.w, b.h, 12);
      ctx.fill();
      ctx.stroke();
      ctx.fillStyle = p.text;
      ctx.font = getComputedStyle(el.firstChild).font;
      const node = el.firstChild.firstChild;
      if (node?.nodeType !== Node.TEXT_NODE) continue;
      const range = document.createRange(),
        r = el.getBoundingClientRect();
      // Reuse the editor's line breaks, including wrapped words.
      const rows = new Map();
      for (let i = 0; i < node.length; i++) {
        range.setStart(node, i);
        range.setEnd(node, i + 1);
        const rect = range.getBoundingClientRect();
        if (!rows.has(rect.top)) rows.set(rect.top, { rect, text: '' });
        rows.get(rect.top).text += node.data[i];
      }
      ctx.textBaseline = 'middle';
      for (const { rect, text } of rows.values())
        ctx.fillText(
          text,
          b.x + (rect.left - r.left) / view.z,
          b.y + (rect.top + rect.height / 2 - r.top) / view.z,
          b.w,
        );
    }
    return { png: cv.toDataURL().split(',')[1], bounds };
  }

  // Plan against a copy so a bad operation cannot partially change a board.
  function plan(batch) {
    const draft = copyScene(),
      refs = Object.create(null);
    const resolve = (id) => (typeof id === 'string' && id.startsWith('$') ? refs[id.slice(1)] : id);
    const box = (id) => {
      const b = draft.boxes.find((b) => b.id === resolve(id));
      if (!b) throw Error('Unknown box');
      return b;
    };
    function change(b, p) {
      if (p.at) [b.x, b.y] = p.at;
      if (p.size) [b.w, b.h] = p.size;
      if (p.xywh) [b.x, b.y, b.w, b.h] = p.xywh;
      for (const field of ['text', 'x', 'y', 'w', 'h']) if (field in p) b[field] = p[field];
      if (typeof b.text !== 'string' || ![b.x, b.y, b.w, b.h].every(Number.isFinite) || b.w <= 0 || b.h <= 0)
        throw Error('Invalid box');
      if (p.color != null) {
        delete b.fc;
        const color = String(p.color).toLowerCase();
        const index = PALETTE.findIndex((c) => c.n === color || c.fill.toLowerCase() === color);
        if (index >= 0) b.c = index;
        else if (/^#[a-f0-9]{6}$/.test(color)) b.fc = color;
        else if (Number.isInteger(p.color) && PALETTE[p.color]) b.c = p.color;
        else throw Error('Unknown color');
      }
    }
    for (const op of batch.ops) {
      if (op.ifVersion != null && String(op.ifVersion) !== String(updatedAt))
        throw Error('Board changed. Read it again.');
      let id;
      switch (op.op) {
        case 'create': {
          if (!['shape', 'sticky', 'text', undefined].includes(op.type))
            throw Error('Paper Canvas supports text boxes and lines');
          const c = center(),
            b = { id: nid('b'), x: sn(c.x - 84), y: sn(c.y - 40), w: 168, h: 80, text: '', c: 0 };
          change(b, op);
          id = b.id;
          draft.boxes.push(b);
          break;
        }
        case 'connect': {
          let a = box(op.from).id,
            b = box(op.to).id;
          if (a === b || op.arrow === 'both') throw Error('Choose two distinct boxes and one direction');
          if (op.arrow === 'start') [a, b] = [b, a];
          id = nid('l');
          draft.lines.push({ id, a, b, c: 0, arrow: op.arrow !== false && op.arrow !== 'none' });
          break;
        }
        case 'update':
          change(box(op.id), op.set);
          break;
        case 'delete': {
          const ids = new Set(op.ids.map(resolve));
          for (const key of ids)
            if (![...draft.boxes, ...draft.lines].some((o) => o.id === key)) throw Error('Unknown object');
          draft.boxes = draft.boxes.filter((b) => !ids.has(b.id));
          draft.lines = draft.lines.filter((l) => ![l.id, l.a, l.b].some((k) => ids.has(k)));
          break;
        }
        case 'layout':
          for (const b of op.ids ? op.ids.map(box) : draft.boxes) {
            b.x = sn(b.x);
            b.y = sn(b.y);
          }
          break;
        case 'move':
        case 'resize':
          for (const b of (op.ids || [op.id]).map(box)) {
            change(
              b,
              op.op === 'resize' ? { size: op.size } : { at: op.to || [b.x + op.by[0], b.y + op.by[1]] },
            );
          }
          break;
        default:
          throw Error('Unsupported Paper Canvas operation');
      }
      if (id && op.ref) refs[op.ref] = id;
    }
    return { draft, refs };
  }
  const proposals = [];
  let reviewedVersion;
  function result(batch, status, extra = {}) {
    post('opsResult', {
      batchId: batch.batchId,
      result: { batchId: batch.batchId, status, ops: [], refs: {}, ...extra },
    });
  }
  function review() {
    const batch = proposals[0];
    $('#proposal').hidden = !batch;
    if (!batch) return;
    try {
      plan(batch);
    } catch (e) {
      result(proposals.shift(), 'rejected', { message: String(e) });
      review();
      return;
    }
    $('#proposal pre').textContent = batch.ops
      .map((op) => {
        const b = getBox(op.id),
          label = b?.text || op.id;
        switch (op.op) {
          case 'create':
            return 'Add box “' + (op.text || '') + '”';
          case 'update':
            return (
              'Update “' +
              label +
              '” · ' +
              Object.entries(op.set)
                .map(([k, v]) => k + ' = ' + v)
                .join(', ')
            );
          case 'delete':
            return 'Delete ' + op.ids.map((id) => getBox(id)?.text || id).join(', ');
          case 'connect':
            return 'Connect ' + (getBox(op.from)?.text || op.from) + ' → ' + (getBox(op.to)?.text || op.to);
          case 'layout':
            return 'Snap ' + (op.ids ? op.ids.length : 'all') + ' boxes to the grid';
          default:
            return JSON.stringify(op);
        }
      })
      .join('\n');
    reviewedVersion = updatedAt;
    result(batch, 'staged');
  }
  $('#discard').onclick = () => {
    result(proposals.shift(), 'discarded');
    review();
  };
  $('#apply').onclick = () => {
    endEdit();
    if (dirty || flight || conflict || dragging) {
      notice('Wait for the canvas to finish saving before applying.');
      return;
    }
    if (updatedAt !== reviewedVersion) {
      review();
      notice('The board changed. Check the updated proposal before applying.');
      return;
    }
    const batch = proposals.shift();
    try {
      const { draft, refs } = plan(batch);
      snap();
      S = draft;
      setSel([]);
      sync();
      pendingResult = { batch, refs };
      save();
      flush();
    } catch (e) {
      result(batch, 'rejected', { message: String(e) });
    }
    review();
  };
  window.addEventListener('brainz', async ({ detail: m }) => {
    switch (m.type) {
      case 'load':
        boardId = m.document?.id || m.boardId;
        baseHash = m.baseHash;
        agentEnabled = m.agentEnabled;
        loadBoard(m.document);
        focusTarget(m.target);
        post('loaded');
        break;
      case 'focus':
        focusTarget(m.target);
        break;
      case 'files':
        endEdit();
        for (const file of m.files) {
          if (!file.image) {
            notice('Drop a PNG or JPEG image to add it to Paper Canvas.');
            continue;
          }
          const { mime, data } = file.image;
          const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
          await addImage(new Blob([bytes], { type: mime }), 0, m.position);
        }
        break;
      case 'saved': {
        if (!flight || flight.revision !== m.revision) return;
        baseHash = m.baseHash;
        if (flight.rename) post('titleCommitted', { title: flight.rename });
        const applied = flight.result;
        if (applied)
          result(applied.batch, 'applied', {
            refs: applied.refs,
            ops: applied.batch.ops.map((_, i) => ({ i, status: 'ok' })),
          });
        if (agentEnabled)
          post('canvasEvent', {
            event: {
              at: updatedAt,
              actor: applied?.batch.actor || 'user',
              kind: applied ? 'batch' : 'save',
              ids: selIds(),
              summary: 'Saved Paper Canvas',
            },
          });
        flight = null;
        if (dirty && !saveT) flush();
        break;
      }
      case 'external':
        if (m.baseHash === baseHash) return;
        if (
          dirty ||
          flight ||
          dragging ||
          editing ||
          document.activeElement === titleEl ||
          m.document.version !== 3 ||
          (m.document.id && m.document.id !== boardId)
        ) {
          conflict = m.baseHash;
          notice(
            'This board changed on disk. Reopen it to load the disk version. Local edits will go to a recovery copy.',
          );
          if (!dragging) post('recover', { document: snapshot() });
        } else {
          baseHash = m.baseHash;
          loadBoard(m.document);
          post('titleChanged', { title });
        }
        break;
      case 'saveError':
        if (flight) {
          dirty = true;
          rename = rename || flight.rename;
          pendingResult = flight.result;
          flight = null;
        }
        notice(m.message);
        break;
      case 'notice':
        notice(m.message);
        break;
      case 'ops':
        if (!agentEnabled) {
          result(m.batch, 'rejected', { message: 'Canvas assistant is disabled' });
          return;
        }
        proposals.push(m.batch);
        if (proposals.length === 1) review();
        break;
      case 'canvasRequest':
        if (!agentEnabled) return;
        try {
          const result = m.request.kind === 'read' ? { context: readable() } : await screenshot(m.request);
          post('canvasResponse', { requestId: m.requestId, result });
        } catch (e) {
          post('canvasResponse', { requestId: m.requestId, result: { error: String(e) } });
        }
    }
  });
  post('ready');
})();
