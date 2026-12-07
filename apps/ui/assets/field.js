// Contour-map background for the empty workspace. Draws on every `canvas.ascii-field`.
// `data-agents` on the canvas, e.g. "claude:working codex:error": working agents raise a
// hill in their colour with rings, resting ones sink, failed ones turn rough and red.
// In the Orbit theme it draws the Lead as a ringed planet in dithered dots instead, with agents as moons.
// `data-inbox` is how many things wait on the person: in Orbit the black hole opens with one
// marker for each, and it sets --hole-x/--hole-y/--hole-r on the parent so a button can sit on it.
// Off when local storage orch.background is "off". Still when the OS asks for reduced motion.
'use strict';
(() => {
  if (window.__legateField) return;
  window.__legateField = true;

  const SPOTS = {
    claude: [0.17, 0.18], codex: [0.84, 0.2], cursor: [0.85, 0.86],
    grok: [0.15, 0.86], lead: [0.5, 0.1], local: [0.5, 0.92],
  };
  const TOKENS = { text: '--text', bg: '--bg', bad: '--bad', brand: '--brand', signal: '--signal', lead: '--ray', claude: '--bot-claude', cursor: '--bot-cursor', grok: '--bot-grok' };
  const LABELS = { working: 'working', resting: 'queued', error: 'failed' };
  const N = 8, R = 150, PX = 12, FRAME_MS = 50;
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  const started = new Map(); // agent -> time it started working, for the rings
  const t0 = performance.now();
  let colors = null, colorsAt = -1e9, metrics = null, font = '';

  function hash(x, y) {
    let h = (x | 0) * 374761393 + (y | 0) * 668265263;
    h = Math.imul(h ^ (h >>> 13), 1274126177);
    return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
  }
  function vnoise(x, y) {
    const xi = Math.floor(x), yi = Math.floor(y), xf = x - xi, yf = y - yi;
    const u = xf * xf * (3 - 2 * xf), v = yf * yf * (3 - 2 * yf);
    const a = hash(xi, yi), b = hash(xi + 1, yi), c = hash(xi, yi + 1), d = hash(xi + 1, yi + 1);
    return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v;
  }
  function fbm(x, y) {
    let s = 0, a = 0.5, f = 1;
    for (let o = 0; o < 3; o++) { s += a * vnoise(x * f, y * f); f *= 2.03; a *= 0.5; }
    return s;
  }
  const mix = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
  const rgba = (c, a) => `rgba(${c[0] | 0},${c[1] | 0},${c[2] | 0},${a})`;

  // Theme colours, resolved through the element so color-mix() and var() come back as rgb().
  function readColors(el) {
    const css = getComputedStyle(el);
    const out = {};
    for (const [key, token] of Object.entries(TOKENS)) {
      el.style.color = `var(${token})`;
      out[key] = (getComputedStyle(el).color.match(/[\d.]+/g) || [128, 128, 128]).slice(0, 3).map(Number);
    }
    el.style.color = '';
    out.codex = out.text;
    out.local = out.text;
    out.muted = mix(out.text, out.bg, 0.36);
    const mono = css.getPropertyValue('--font-mono').trim() || 'Consolas, monospace';
    return { out, font: `500 ${PX}px ${mono}` };
  }

  function cellMetrics(g) {
    g.font = font;
    const w = g.measureText('M').width;
    const cap = g.measureText('H').actualBoundingBoxAscent || PX * 0.7;
    const h = Math.round(PX * 1.2 * 10) / 10;
    return { w, h, base: (h + cap) / 2 };
  }

  function parseAgents(text) {
    return (text || '').split(/\s+/).filter(Boolean).map((item) => {
      const [id, state] = item.split(':');
      return { id, state };
    }).filter((a) => SPOTS[a.id] && LABELS[a.state]);
  }

  // Size the backing store to the element; null while it has no size.
  function fit(cv) {
    const W = cv.clientWidth, H = cv.clientHeight;
    if (!W || !H) return null;
    const dpr = window.devicePixelRatio || 1;
    if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) {
      cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
    }
    return { W, H, dpr };
  }

  function refreshColors(cv, now) {
    if (now - colorsAt > 1000 || !colors) {
      const read = readColors(cv);
      colors = read.out; colorsAt = now;
      if (read.font !== font) { font = read.font; metrics = null; }
    }
  }

  // Keep the heading and buttons clear: 0 near the canvas's siblings, 1 from 76px away.
  function fader(cv) {
    // Behind the see-through terminals the whole scene shows.
    if (cv.classList.contains('is-backdrop')) return () => 1;
    const box = cv.getBoundingClientRect();
    let clear = null;
    for (const el of cv.parentElement.children) {
      if (el === cv || el.classList.contains('field-hit')) continue;
      const b = el.getBoundingClientRect();
      if (!b.width && !b.height) continue;
      const r = { left: b.left - box.left, top: b.top - box.top, right: b.right - box.left, bottom: b.bottom - box.top };
      clear = clear ? {
        left: Math.min(clear.left, r.left), top: Math.min(clear.top, r.top),
        right: Math.max(clear.right, r.right), bottom: Math.max(clear.bottom, r.bottom),
      } : r;
    }
    return (x, y) => {
      if (!clear) return 1;
      const dx = Math.max(clear.left - 16 - x, 0, x - clear.right - 16), dy = Math.max(clear.top - 16 - y, 0, y - clear.bottom - 16);
      return Math.min(1, Math.hypot(dx, dy) / 60);
    };
  }

  function draw(cv, t, now) {
    const size = fit(cv);
    if (!size) return;
    const { W, H, dpr } = size;
    const g = cv.getContext('2d');
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, W, H);
    refreshColors(cv, now);
    if (!metrics) metrics = cellMetrics(g);
    const m = metrics, C = colors;
    g.font = font; g.textBaseline = 'alphabetic';
    const fade = fader(cv);

    const agents = parseAgents(cv.dataset.agents);
    for (const a of agents) {
      if (a.state === 'working' && !started.has(a.id)) started.set(a.id, t);
      if (a.state !== 'working') started.delete(a.id);
    }
    for (const id of [...started.keys()]) if (!agents.some((a) => a.id === id)) started.delete(id);
    const hills = agents.map((a) => ({
      a, color: C[a.id] || C.text, emit: started.get(a.id) || 0,
      px: W * SPOTS[a.id][0], py: H * SPOTS[a.id][1],
    }));

    // Heights on cell corners; a cell gets a glyph only where a contour crosses it (marching squares).
    const cols = Math.ceil(W / m.w), rows = Math.ceil(H / m.h), VC = cols + 1, K = hills.length;
    const height = new Float32Array(VC * (rows + 1)), inf = new Float32Array(VC * (rows + 1) * Math.max(K, 1));
    for (let r = 0; r <= rows; r++) for (let c = 0; c <= cols; c++) {
      const x = c * m.w, y = r * m.h, i = r * VC + c;
      const px = x / 520, py = y / 520;
      const qx = fbm(px + t * 0.012, py), qy = fbm(px + 5.2, py + 1.3 - t * 0.01);
      let h = fbm(px + 1.3 * qx, py + 1.3 * qy);
      for (let k = 0; k < K; k++) {
        const hl = hills[k], d = Math.hypot(x - hl.px, y - hl.py), w = Math.exp(-((d / R) ** 2));
        inf[i * K + k] = w;
        if (hl.a.state === 'working') {
          h += 0.3 * (0.9 + 0.1 * Math.sin(t * 1.4 + k)) * w;
          if (!still.matches) for (let n = 0; n < 2; n++) {
            const age = ((t - hl.emit) % 3.2 + 3.2) % 3.2 + n * 3.2;
            h += 0.07 * Math.exp(-(((d - age * 85) / 22) ** 2)) * Math.exp(-age / 2.2);
          }
        } else if (hl.a.state === 'resting') h -= 0.08 * w;
        else h += 0.12 * w * (vnoise(x / 26, y / 26 + t * 4) - 0.5);
      }
      height[i] = h * N;
    }

    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
      const i = r * VC + c, a00 = height[i], a10 = height[i + 1], a01 = height[i + VC], a11 = height[i + VC + 1];
      const lo = Math.min(a00, a10, a01, a11), hi = Math.max(a00, a10, a01, a11);
      if (Math.floor(hi) === Math.floor(lo)) continue;
      const hc = (a00 + a10 + a01 + a11) / 4;
      let level = Math.round(hc);
      if (level < lo || level > hi) level = level < lo ? Math.ceil(lo) : Math.floor(hi);
      const gx = ((a10 - a00) + (a11 - a01)) / (2 * m.w), gy = ((a01 - a00) + (a11 - a10)) / (2 * m.h);
      const gl = Math.hypot(gx, gy); if (gl < 1e-6) continue;
      const nx = gx / gl, ny = gy / gl, sd = (level - hc) / gl, oy = ny * sd, ox = nx * sd;
      if (Math.abs(ox) > 0.5 * m.w || Math.abs(oy) > 0.5 * m.h) continue;
      const ang = ((Math.atan2(nx, ny) * 180 / Math.PI) % 180 + 180) % 180;
      const diag = (ang >= 28 && ang < 75) || (ang > 105 && ang <= 152);
      let ch;
      if (ang < 28 || ang > 152 || (diag && oy > 0.26 * m.h)) {
        const f = oy / m.h;
        ch = f > 0.26 ? '_' : f > 0.08 ? '.' : f > -0.18 ? '-' : "'";
      } else if (diag && oy < -0.26 * m.h) continue;
      else if (ang < 75) ch = '/';
      else if (ang <= 105) ch = '|';
      else ch = '\\';
      const x = c * m.w, y = r * m.h;
      const a = fade(x + m.w / 2, y + m.h / 2); if (a <= 0) continue;
      let col = C.text, w = 0;
      for (let k = 0; k < K; k++) {
        const hl = hills[k], v = inf[i * K + k];
        if (v < 0.02) continue;
        const resting = hl.a.state === 'resting';
        const tone = hl.a.state === 'error' ? C.bad : resting ? C.muted : hl.color;
        col = mix(col, tone, Math.min(1, v * 1.3) * (resting ? 0.4 : 1));
        w = Math.max(w, resting ? 0 : v);
      }
      const index = ((level % 5) + 5) % 5 === 0;
      g.fillStyle = rgba(col, a * (index ? 0.26 : 0.14) * (1 + 1.6 * w));
      g.fillText(ch, x, y + m.base);
    }

    g.font = font.replace(`${PX}px`, '10px');
    for (const hl of hills) {
      const tone = hl.a.state === 'error' ? C.bad : hl.a.state === 'resting' ? C.muted : hl.color;
      g.fillStyle = rgba(tone, 0.75 * fade(hl.px, hl.py));
      const text = `+ ${hl.a.id} · ${LABELS[hl.a.state]}`;
      const x = Math.max(6, Math.min(hl.px - 4, W - g.measureText(text).width - 6));
      g.fillText(text, x, hl.py + 4);
    }
  }

  // Orbit theme: a brightness per dot cell, shown through a 4x4 ordered dither so bright areas
  // fill in and dim ones thin out. Cells are in device pixels so the dots stay crisp at any zoom.
  const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map((v) => (v + 0.5) / 16);
  // Each agent's moon: height above the horizon (share of the canvas height), crossings per
  // second, start. Fixed per agent so each moon keeps its lane.
  const MOONS = {
    claude: [0.16, 0.045, 0.1], codex: [0.25, 0.035, 0.5], cursor: [0.34, 0.03, 0.85],
    grok: [0.43, 0.025, 0.3], local: [0.52, 0.02, 0.65],
  };
  const ORBIT_ALPHA = 0.9;
  const frames = new WeakMap(); // canvas -> buffers reused between frames
  // The black hole that opens above the heading while the Lead thinks. Disk particles: radius in
  // shadow radii, start angle, angular speed, brightness. Shared by every canvas.
  const DISK = Array.from({ length: 6000 }, (_, i) => {
    const r = 1.45 + 3.45 * Math.pow(hash(i, 1), 1.7);
    return { r, th: hash(i, 2) * Math.PI * 2, w: 1.8 * Math.pow(1.45 / r, 1.5), b: 0.42 * Math.pow(1.45 / r, 0.9) * (0.4 + hash(i, 3)) };
  });
  const motion = new WeakMap(); // canvas -> how far the hole has opened and the moons have fallen in
  const ease = (v) => v * v * (3 - 2 * v);

  function drawOrbit(cv, t, now) {
    const size = fit(cv);
    if (!size) return;
    const { dpr } = size, CW = cv.width, CH = cv.height;
    refreshColors(cv, now);
    const C = colors, fade = fader(cv);
    const P = Math.max(2, Math.round(3 * dpr)), D = P - 1; // dot pitch and dot size, device pixels
    const cols = Math.ceil(CW / P), rows = Math.ceil(CH / P);
    let f = frames.get(cv);
    if (!f || f.img.width !== CW || f.img.height !== CH || f.val.length !== cols * rows) {
      const img = new ImageData(CW, CH);
      f = { img, px: new Uint32Array(img.data.buffer), val: new Float32Array(cols * rows), tint: new Uint8Array(cols * rows) };
      frames.set(cv, f);
    }
    const { val, tint, px } = f;
    val.fill(0); tint.fill(0);

    const agents = parseAgents(cv.dataset.agents);
    const leadBusy = agents.some((a) => a.id === 'lead' && a.state === 'working');
    const waiting = Math.min(9, parseInt(cv.dataset.inbox, 10) || 0);
    const k = Math.max(1, rows / 135); // moons grow with the canvas; the rim stays thin

    // While the Lead thinks a black hole opens and pulls the moons in; after, they drift back out.
    // It also stays open while anything waits on the person.
    const mo = motion.get(cv) || { hole: 0, fall: 0, last: now };
    motion.set(cv, mo);
    const dt = Math.min(0.1, Math.max(0, (now - mo.last) / 1000));
    mo.last = now;
    const towards = (v, goal, rate) => (still.matches ? goal : v + Math.sign(goal - v) * Math.min(Math.abs(goal - v), rate * dt));
    mo.fall = towards(mo.fall, leadBusy ? 1 : 0, leadBusy ? 1 / 6 : 1 / 2.5);
    mo.hole = towards(mo.hole, leadBusy || waiting > 0 || mo.fall > 0.02 ? 1 : 0, 1 / 1.5);
    const open = ease(mo.hole), fall = ease(mo.fall);
    const RS = Math.max(6, Math.min(16, rows * 0.05)), rs = RS * open;
    const hx = cols / 2, hy = Math.max(rows * 0.14, RS * 2.4 + 2);
    if (!cv.classList.contains('is-backdrop')) {
      const at = `${((hx * P) / dpr).toFixed(1)} ${((hy * P) / dpr).toFixed(1)} ${((RS * 1.9 * P) / dpr).toFixed(1)}`;
      if (cv.dataset.hole !== at) {
        cv.dataset.hole = at;
        const [x, y, r] = at.split(' ');
        cv.parentElement.style.setProperty('--hole-x', `${x}px`);
        cv.parentElement.style.setProperty('--hole-y', `${y}px`);
        cv.parentElement.style.setProperty('--hole-r', `${r}px`);
      }
    }

    for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) {
      const h = hash(x * 7 + 11, y * 13 + 5);
      if (h < 0.0035) val[y * cols + x] = 0.5 + 0.45 * Math.sin(t * 1.7 + h * 4000);
    }

    // The Lead: a huge planet whose lit edge runs along the bottom, with the sun just under the
    // rim. While the Lead works the glow pulses and an aurora ripples along it.
    const R = cols * 1.1, cx = cols / 2, top = rows * 0.85, cy = top + R;
    const pulse = leadBusy ? 1.0 + 0.15 * Math.sin(t * 2.2) : 0.9 + 0.1 * Math.sin(t * 0.7);
    for (let y = Math.max(0, Math.floor(top - 40)); y < rows; y++) for (let x = 0; x < cols; x++) {
      const dx = x - cx, dy = y - cy, d = Math.hypot(dx, dy), h = d - R, i = y * cols + x;
      const up = Math.pow(Math.max(0, -dy / d), 5);
      let b;
      if (h >= 0) {
        b = (1.1 * Math.exp(-h / 2.6) + 0.26 * Math.exp(-h / 10)) * up * pulse;
        if (leadBusy) b += 0.14 * Math.exp(-h / 7) * (0.5 + 0.5 * Math.sin(x * 0.09 - t * 3)) * up;
      } else {
        b = 1.2 * Math.exp(h / 1.2) * up; // the lit rim; the night side stays black
      }
      b += 0.9 * Math.exp(-(dx * dx) / (cols * cols * 0.04) - (h * h) / 6) * pulse;
      val[i] = h < 0 ? b : Math.max(val[i], b);
    }

    // The hole: the far half of the disk and its image bent over the top, the photon ring and
    // shadow, then the near half of the disk across the front.
    if (open > 0.01) {
      const add = (x, y, b) => { if (x >= 0 && y >= 0 && x < cols && y < rows) val[(y | 0) * cols + (x | 0)] += b * open; };
      const lit = (p, th, c) => p.b * (1 + 0.55 * -c) * (0.55 + 0.45 * Math.sin(th * 3 + p.r * 4));
      for (const p of DISK) {
        const th = p.th + t * p.w, c = Math.cos(th), sn = Math.sin(th);
        if (sn >= 0) {
          const rho = rs * (1.12 + (p.r - 1.45) * 0.08);
          add(hx + rho * c, hy + rho * sn * 0.9, lit(p, th, c) * 0.35);
          continue;
        }
        const x = hx + p.r * rs * c, y = hy + p.r * rs * sn * 0.2;
        if ((x - hx) ** 2 + (y - hy) ** 2 > (rs * 1.1) ** 2) add(x, y, lit(p, th, c));
        const rho = rs * (1.22 + (p.r - 1.45) * 0.16);
        add(hx + rho * c, hy + rho * sn * 0.95, lit(p, th, c) * 1.1);
      }
      const ext = Math.ceil(rs * 1.3) + 1;
      for (let y = Math.max(0, Math.floor(hy - ext)); y < Math.min(rows, hy + ext); y++) {
        for (let x = Math.max(0, Math.floor(hx - ext)); x < Math.min(cols, hx + ext); x++) {
          const d = Math.hypot(x - hx, y - hy), i = y * cols + x;
          if (d < rs) val[i] = 0;
          else if (d < rs * 1.2) val[i] += 0.9 * open * Math.exp(-((d - rs * 1.07) ** 2) / 0.6);
        }
      }
      for (const p of DISK) {
        const th = p.th + t * p.w, c = Math.cos(th), sn = Math.sin(th);
        if (sn >= 0) add(hx + p.r * rs * c, hy + p.r * rs * sn * 0.2, lit(p, th, c));
      }
    }

    // Agents: moons crossing the sky. Working ones are bright with a trail, queued ones dim,
    // failed ones flicker. They are lit from the sun under the rim.
    const span = Math.asin(Math.min(1, (cols * 0.62) / R)); // half the arc that crosses the view
    const put = (x, y, b, n) => {
      if (x < 0 || y < 0 || x >= cols || y >= rows) return;
      if ((x - cx) ** 2 + (y - cy) ** 2 < R * R) return; // below the horizon
      if ((x - hx) ** 2 + (y - hy) ** 2 < rs * rs) return; // inside the hole
      const i = (y | 0) * cols + (x | 0);
      if (b > val[i]) { val[i] = b; tint[i] = n; }
    };
    // Falling in: spiral toward the hole, shrinking and flattening into its disk.
    const pull = ([x, y], s) => {
      if (s <= 0) return [x, y];
      const dx = x - hx, dy = y - hy, a = s * 5, sc = (1 - s) ** 2;
      return [hx + (dx * Math.cos(a) - dy * Math.sin(a)) * sc, hy + (dx * Math.sin(a) + dy * Math.cos(a)) * sc * (1 - 0.7 * s)];
    };
    const tones = [null], labels = [];
    for (const a of agents) {
      const lane = MOONS[a.id];
      if (!lane) continue;
      const tone = a.state === 'error' ? C.bad : a.state === 'resting' ? C.muted : C[a.id] || C.text;
      tones.push(tone);
      const n = tones.length - 1, dist = R + lane[0] * rows, working = a.state === 'working';
      const phase = (((lane[2] + t * lane[1]) % 1) + 1) % 1, phi = (phase * 2 - 1) * span;
      const at = (q) => [cx + dist * Math.sin(q), cy - dist * Math.cos(q)];
      if (working || fall > 0) {
        const step = (40 * k) / dist / 70;
        for (let j = 1; j < 70; j++) {
          const [x, y] = pull(at(phi - j * step), Math.max(0, fall - j * 0.004));
          put(x, y, (working ? 1.05 : 0.6) * (1 - j / 70), n);
        }
      }
      const [mx, my] = pull(at(phi), fall), rad = 2.2 * k * (1 - 0.6 * fall);
      let lx = cx - mx, ly = top - my, lz = Math.hypot(lx, ly) * 0.5;
      const ln = Math.hypot(lx, ly, lz); lx /= ln; ly /= ln; lz /= ln;
      const glow = working ? 1.25 : a.state === 'resting' ? 0.55 : 0.5 + 0.5 * hash(Math.floor(t * 8), n);
      for (let y = Math.floor(my - rad - 3); y <= my + rad + 3; y++) for (let x = Math.floor(mx - rad - 3); x <= mx + rad + 3; x++) {
        const dx = x - mx, dy = y - my, d2 = dx * dx + dy * dy;
        if (d2 < rad * rad) {
          const nz = Math.sqrt(rad * rad - d2);
          put(x, y, (Math.max(0, (dx * lx + dy * ly + nz * lz) / rad) * 1.1 + 0.12) * glow, n);
        } else if (working) {
          put(x, y, 0.5 * Math.exp(-(Math.sqrt(d2) - rad) / 1.4) * (0.8 + 0.2 * Math.sin(t * 4)), n);
        }
      }
      if (fall < 0.4 && mx > -rad && mx < cols + rad) labels.push({ a, tone, x: ((mx + rad) * P) / dpr + 8, y: (my * P) / dpr + 4 });
    }

    // What waits on the person: small bright bodies circling just outside the ring, tilted like
    // the disk, slowly turning as if drawn in.
    if (waiting > 0 && open > 0.01) {
      tones.push(C.signal);
      const n = tones.length - 1, ring = rs * 1.75, rad = 1.8 * k;
      for (let j = 0; j < waiting; j++) {
        const a = (j / waiting) * Math.PI * 2 + t * 0.35;
        const mx = hx + ring * Math.cos(a), my = hy + ring * Math.sin(a) * 0.4;
        for (let y = Math.floor(my - rad - 2); y <= my + rad + 2; y++) for (let x = Math.floor(mx - rad - 2); x <= mx + rad + 2; x++) {
          const d = Math.hypot(x - mx, y - my);
          put(x, y, d < rad ? 1.3 : 0.45 * Math.exp(-(d - rad) / 1.2) * (0.8 + 0.2 * Math.sin(t * 3 + j)), n);
        }
      }
    }

    px.fill(0);
    const lo = mix(C.bg, C.brand, 0.75), hi = C.lead;
    for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) {
      const i = y * cols + x, raw = val[i];
      if (raw <= 0) continue;
      const v = 1 - Math.exp(-2.4 * raw);
      if (v <= BAYER[(y & 3) * 4 + (x & 3)] * (0.75 + 0.5 * hash(x, y))) continue; // jitter breaks up the grid
      const alpha = ORBIT_ALPHA * fade(((x + 0.5) * P) / dpr, ((y + 0.5) * P) / dpr);
      if (alpha <= 0.02) continue;
      const tone = tones[tint[i]];
      let r, g, b;
      if (tone) {
        const w = 0.55 + 0.45 * v;
        r = C.bg[0] + (tone[0] - C.bg[0]) * w; g = C.bg[1] + (tone[1] - C.bg[1]) * w; b = C.bg[2] + (tone[2] - C.bg[2]) * w;
      } else {
        r = lo[0] + (hi[0] - lo[0]) * v; g = lo[1] + (hi[1] - lo[1]) * v; b = lo[2] + (hi[2] - lo[2]) * v;
      }
      const word = (((alpha * 255) | 0) << 24 | (b | 0) << 16 | (g | 0) << 8 | (r | 0)) >>> 0;
      for (let dy = 0; dy < D && y * P + dy < CH; dy++) {
        const row = (y * P + dy) * CW + x * P;
        for (let dx = 0; dx < D && x * P + dx < CW; dx++) px[row + dx] = word;
      }
    }
    const g = cv.getContext('2d');
    g.putImageData(f.img, 0, 0);

    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.font = font.replace(`${PX}px`, '10px'); g.textBaseline = 'alphabetic';
    for (const l of labels) {
      const text = `+ ${l.a.id} · ${LABELS[l.a.state]}`;
      g.fillStyle = rgba(l.tone, 0.75 * fade(l.x, l.y));
      g.fillText(text, Math.max(6, Math.min(l.x, size.W - g.measureText(text).width - 6)), l.y);
    }
    if (waiting > 0 && open > 0.5) {
      const count = parseInt(cv.dataset.inbox, 10);
      const text = `${count} ${count === 1 ? 'needs' : 'need'} you`;
      const lx = (hx * P) / dpr, ly = ((hy + RS * 1.25) * P) / dpr + 14;
      g.textAlign = 'center';
      g.fillStyle = rgba(C.signal, 0.85 * open * fade(lx, ly));
      g.fillText(text, lx, ly);
      g.textAlign = 'start';
    }
  }

  // Reduced motion: redraw only when something it shows changes.
  function tick() {
    const now = performance.now();
    let off = false;
    try { off = localStorage.getItem('orch.background') === 'off'; } catch { /* storage blocked: leave it on */ }
    const canvases = document.hidden ? [] : document.querySelectorAll('canvas.ascii-field');
    const t = still.matches ? 0 : (now - t0) / 1000;
    for (const cv of canvases) {
      if (off) {
        if (cv.width) { cv.width = 0; delete cv.dataset.drawn; }
        continue;
      }
      if (still.matches) {
        const key = `${cv.clientWidth}x${cv.clientHeight} ${cv.dataset.agents} ${cv.dataset.inbox} ${document.documentElement.dataset.theme}`;
        if (key === cv.dataset.drawn) continue;
        cv.dataset.drawn = key;
      }
      (document.documentElement.dataset.theme === 'orbit' ? drawOrbit : draw)(cv, t, now);
    }
    setTimeout(() => requestAnimationFrame(tick), canvases.length && !off && !still.matches ? FRAME_MS : 500);
  }
  tick();
})();
