//! Scripts the browser screen runs in the page. They never change the page: refs live in a
//! `Map` on `window`, not in attributes.

/// An outline of the page: headings, landmarks, text, and every control with a ref (`e12`)
/// the page tools act on. Returns `{ title, url, snapshot, refs }`.
pub const SNAPSHOT: &str = r#"(() => {
  const LIMIT = 16000;
  const refs = new Map();
  window.__legateRefs = refs;
  let next = 1, size = 0, cut = false;
  const lines = [];
  const push = (depth, text) => {
    if (cut) return;
    const line = '  '.repeat(Math.min(depth, 12)) + text;
    size += line.length + 1;
    if (size > LIMIT) { cut = true; return; }
    lines.push(line);
  };
  const clean = s => String(s || '').replace(/\s+/g, ' ').trim();
  const short = (s, n) => { s = clean(s); return s.length > n ? s.slice(0, n - 1) + '…' : s; };
  const quote = s => '"' + s.replace(/"/g, '\\"') + '"';
  const style = el => getComputedStyle(el);
  const shown = el => {
    const st = style(el);
    if (st.display === 'none' || st.visibility === 'hidden' || st.visibility === 'collapse') return false;
    if (st.display === 'contents') return true;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  const inView = el => {
    const r = el.getBoundingClientRect();
    return r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
  };
  const label = el => {
    const aria = el.getAttribute('aria-label');
    if (clean(aria)) return aria;
    const by = el.getAttribute('aria-labelledby');
    if (by) {
      const text = by.split(/\s+/).map(id => (document.getElementById(id) || {}).innerText || '').join(' ');
      if (clean(text)) return text;
    }
    if (el.labels && el.labels.length) return el.labels[0].innerText;
    return el.getAttribute('alt') || el.getAttribute('title') || el.getAttribute('placeholder') || '';
  };
  const INPUT_ROLES = { checkbox: 'checkbox', radio: 'radio', submit: 'button', button: 'button',
    reset: 'button', image: 'button', range: 'slider', file: 'file', color: 'color',
    search: 'searchbox', number: 'spinbutton' };
  const LANDMARKS = { nav: 'navigation', main: 'main', header: 'banner', footer: 'contentinfo',
    aside: 'complementary', form: 'form', dialog: 'dialog', table: 'table', ul: 'list',
    ol: 'list', li: 'listitem', tr: 'row' };
  const role = el => {
    const given = el.getAttribute('role');
    if (given) return given.split(/\s+/)[0];
    const tag = el.tagName.toLowerCase();
    if (tag === 'a' && el.hasAttribute('href')) return 'link';
    if (tag === 'button' || tag === 'summary') return 'button';
    if (tag === 'select') return el.multiple ? 'listbox' : 'combobox';
    if (tag === 'textarea') return 'textbox';
    if (tag === 'input') {
      const type = (el.getAttribute('type') || 'text').toLowerCase();
      return type === 'hidden' ? null : (INPUT_ROLES[type] || 'textbox');
    }
    if (/^h[1-6]$/.test(tag)) return 'heading';
    if (tag === 'img') return 'img';
    if (tag === 'iframe') return 'iframe';
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return 'textbox';
    return LANDMARKS[tag] || null;
  };
  const CONTROLS = new Set(['link', 'button', 'checkbox', 'radio', 'combobox', 'listbox', 'textbox',
    'searchbox', 'slider', 'file', 'color', 'switch', 'tab', 'menuitem', 'menuitemcheckbox',
    'menuitemradio', 'option', 'treeitem', 'spinbutton', 'clickable']);
  const pointer = el => {
    if (style(el).cursor !== 'pointer') return false;
    const parent = el.parentElement;
    return !(parent && style(parent).cursor === 'pointer') && !el.closest('a,button,label,[role]');
  };
  const control = (el, r, depth) => {
    const ref = 'e' + next++;
    refs.set(ref, new WeakRef(el));
    const tag = el.tagName.toLowerCase();
    let name = short(label(el) || el.innerText || (tag === 'input' && ['submit', 'button'].includes(el.type) ? el.value : ''), 80);
    let extra = '';
    if (['textbox', 'searchbox', 'spinbutton'].includes(r) && el.value) extra += ' value=' + quote(short(el.value, 80));
    if (tag === 'select') extra += ' value=' + quote(short((el.options[el.selectedIndex] || {}).text || '', 60));
    if (['checkbox', 'radio', 'switch'].includes(r) && (el.checked || el.getAttribute('aria-checked') === 'true')) extra += ' checked';
    if (el.getAttribute('aria-expanded') === 'true') extra += ' expanded';
    if (el.getAttribute('aria-selected') === 'true') extra += ' selected';
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') extra += ' disabled';
    if (r === 'link') extra += ' -> ' + short(el.getAttribute('href'), 90);
    if (!inView(el)) extra += ' (off screen)';
    push(depth, r + ' ' + quote(name) + ' [ref=' + ref + ']' + extra);
    if (tag === 'select') {
      for (const option of el.options) push(depth + 1, 'option ' + quote(short(option.text, 60)) + (option.selected ? ' selected' : ''));
    }
  };
  const walk = (node, depth) => {
    for (const child of node.childNodes) {
      if (cut) return;
      if (child.nodeType === 3) {
        const text = short(child.textContent, 240);
        if (text) push(depth, 'text: ' + text);
        continue;
      }
      if (child.nodeType !== 1) continue;
      const el = child;
      const tag = el.tagName.toLowerCase();
      if (['script', 'style', 'noscript', 'template', 'head', 'meta', 'link', 'svg', 'canvas'].includes(tag)) {
        if ((tag === 'svg' || tag === 'canvas') && clean(label(el))) push(depth, 'img ' + quote(short(label(el), 80)));
        continue;
      }
      if (!shown(el)) continue;
      let r = role(el);
      if (!r && pointer(el)) r = 'clickable';
      if (r && CONTROLS.has(r)) { control(el, r, depth); continue; }
      if (r === 'heading') {
        const level = /^h[1-6]$/.test(tag) ? ' ' + tag[1] : '';
        push(depth, 'heading' + level + ' ' + quote(short(el.innerText, 140)));
        continue;
      }
      if (r === 'img') {
        const name = short(label(el), 80);
        if (name) push(depth, 'img ' + quote(name));
        continue;
      }
      if (r === 'iframe') {
        push(depth, 'iframe ' + short(el.getAttribute('src') || '', 90) + ' (use the screenshot tools inside it)');
        continue;
      }
      if (r) {
        const name = clean(label(el));
        push(depth, r + (name ? ' ' + quote(short(name, 60)) : ''));
        walk(el, depth + 1);
        if (el.shadowRoot) walk(el.shadowRoot, depth + 1);
        continue;
      }
      walk(el, depth);
      if (el.shadowRoot) walk(el.shadowRoot, depth);
    }
  };
  if (document.body) walk(document.body, 0);
  const scrolled = Math.round(scrollY), height = Math.round(document.documentElement.scrollHeight);
  return {
    title: document.title,
    url: location.href,
    snapshot: lines.join('\n') + (cut ? '\n… (cut short: scroll, or use find or text)' : ''),
    refs: next - 1,
    scroll: scrolled + ' of ' + height + ' px',
  };
})()"#;

/// Bring a ref's element into view and say where its centre is: `{ x, y, hit }` in CSS pixels,
/// where `hit` is whether a click there lands on it. `{ error }` when the ref is unknown.
pub const LOCATE: &str = r#"((ref) => {
  const held = window.__legateRefs && window.__legateRefs.get(ref);
  const el = held && held.deref();
  if (!el || !el.isConnected) return { error: 'ref ' + ref + ' is out of date: take a new snapshot' };
  el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
  const r = el.getBoundingClientRect();
  const x = r.left + r.width / 2, y = r.top + r.height / 2;
  const at = document.elementFromPoint(x, y);
  const hit = !!at && (at === el || el.contains(at) || at.contains(el) || (at.labels && [...at.labels].includes(el)));
  return { x, y, hit, width: r.width, height: r.height };
})"#;

/// Click a ref's element directly (when something covers it).
pub const CLICK: &str = r#"((ref) => {
  const held = window.__legateRefs && window.__legateRefs.get(ref);
  const el = held && held.deref();
  if (!el || !el.isConnected) return { error: 'ref ' + ref + ' is out of date: take a new snapshot' };
  el.click();
  return { ok: true };
})"#;

/// Focus a ref's element, and select what is in it when `clear` is set.
pub const FOCUS: &str = r#"((ref, clear) => {
  const held = window.__legateRefs && window.__legateRefs.get(ref);
  const el = held && held.deref();
  if (!el || !el.isConnected) return { error: 'ref ' + ref + ' is out of date: take a new snapshot' };
  el.scrollIntoView({ block: 'center', behavior: 'instant' });
  el.focus();
  if (clear) {
    if (typeof el.select === 'function') el.select();
    else if (el.isContentEditable) { const range = document.createRange(); range.selectNodeContents(el); const sel = getSelection(); sel.removeAllRanges(); sel.addRange(range); }
  }
  const tag = el.tagName.toLowerCase();
  const typable = tag === 'textarea' || el.isContentEditable || (tag === 'input' && !['checkbox', 'radio', 'submit', 'button', 'reset', 'file', 'image', 'range', 'color'].includes((el.type || '').toLowerCase()));
  return { ok: true, typable, focused: document.activeElement === el };
})"#;

/// Choose options in a `<select>` by their text or value.
pub const SELECT: &str = r#"((ref, wanted) => {
  const held = window.__legateRefs && window.__legateRefs.get(ref);
  const el = held && held.deref();
  if (!el || !el.isConnected) return { error: 'ref ' + ref + ' is out of date: take a new snapshot' };
  if (el.tagName.toLowerCase() !== 'select') return { error: 'ref ' + ref + ' is not a drop-down list: click it and pick from what opens' };
  const want = wanted.map(w => String(w).trim().toLowerCase());
  let chosen = [];
  for (const option of el.options) {
    const match = want.includes(option.text.trim().toLowerCase()) || want.includes(String(option.value).toLowerCase());
    if (el.multiple) option.selected = match;
    if (match) { chosen.push(option.text.trim()); if (!el.multiple) { el.value = option.value; break; } }
  }
  if (!chosen.length) return { error: 'no option matches ' + wanted.join(', ') + '; options: ' + [...el.options].map(o => o.text.trim()).join(' | ') };
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return { ok: true, chosen };
})"#;

/// The page's visible text, cut to `limit` characters.
pub const TEXT: &str = r#"((limit) => {
  const text = (document.body ? document.body.innerText : '').replace(/\n{3,}/g, '\n\n').trim();
  return { title: document.title, url: location.href, text: text.length > limit ? text.slice(0, limit) + '\n… (cut short)' : text, length: text.length };
})"#;

/// Lines of the page's text that contain `query`.
pub const FIND: &str = r#"((query) => {
  const want = query.toLowerCase();
  const lines = (document.body ? document.body.innerText : '').split('\n').map(l => l.trim()).filter(Boolean);
  const hits = lines.filter(l => l.toLowerCase().includes(want)).slice(0, 40).map(l => l.length > 300 ? l.slice(0, 299) + '…' : l);
  return { hits, total: lines.filter(l => l.toLowerCase().includes(want)).length };
})"#;

/// Whether `text` is on the page.
pub const HAS_TEXT: &str = r#"((text) => !!document.body && document.body.innerText.toLowerCase().includes(text.toLowerCase()))"#;

/// `document.readyState`.
pub const READY: &str = "document.readyState";
