'use strict';
const $ = (s, el = document) => el.querySelector(s);
const app = $('#app'), token = $('meta[name=token]').content;
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const n = (x) => Number(x || 0).toLocaleString('en-US');
const some = (x, one, many = one + 's') => `${n(x)} ${x === 1 ? one : many}`;
const size = (b) => b >= 1e12 ? (b / 1e12).toFixed(1) + ' TB' : b >= 1e9 ? (b / 1e9).toFixed(1) + ' GB' : b >= 1e6 ? (b / 1e6).toFixed(1) + ' MB' : Math.ceil((b || 0) / 1e3) + ' KB';
const day = (t) => t ? new Date(t.slice(0, 10) + 'T12:00').toLocaleDateString('en-US', { month: 'long', day: 'numeric', year: 'numeric' }) : 'No date';
const month = (m) => new Date(m + '-15T12:00').toLocaleDateString('en-US', { month: 'long', year: 'numeric' });
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}`;
const opts = (list, now) => list.map(([v, t]) => `<option value="${esc(v)}" ${String(now ?? '') === String(v) ? 'selected' : ''}>${esc(t)}</option>`).join('');

let state = null, view = null, loading = 0, dragging = false;
const ui = Object.assign({ pile: 'dup', mode: 'grid', sort: 'big', streets: false }, JSON.parse(localStorage.getItem('photo-cleanup-2') || '{}'), { filter: {}, only: [], showFilters: false, menu: null, rename: null, removing: null, adding: null, q: '' });
const save = () => localStorage.setItem('photo-cleanup-2', JSON.stringify({ pile: ui.pile, mode: ui.mode, sort: ui.sort, streets: ui.streets }));

async function call(path, body) {
  const r = await fetch('/api/' + path, body === undefined ? {} : { method: 'POST', headers: { 'X-Token': token, 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const d = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(d.error || 'The app stopped responding. Reload the page.');
  return d;
}
const query = (o) => Object.entries(o).map(([k, v]) => `${k}=${encodeURIComponent(typeof v === 'object' ? JSON.stringify(v) : v)}`).join('&');
let sayTimer;
function say(text, bad) { const s = $('#status'); s.textContent = text; s.classList.toggle('bad', !!bad); clearTimeout(sayTimer); sayTimer = setTimeout(() => { s.textContent = ''; }, bad ? 12000 : 5000); }
const guard = (fn) => async (...a) => { try { return await fn(...a); } catch (e) { say(e.message, true); } };

const filter = () => ({ ...ui.filter, sources: ui.only.length ? ui.only : null, q: ui.q || '' });
const pileFilter = () => ({ ...filter(), q: '' });
const PAGE = 120;
async function fetchPages(path, params, want, pageSize = PAGE) {
  const items = [];
  let total = 0;
  while (items.length < want) {
    const r = await call(path + '?' + query({ ...params, offset: items.length, limit: Math.min(pageSize, want - items.length) }));
    total = r.total || 0;
    const chunk = r.items || [];
    items.push(...chunk);
    if (!chunk.length || items.length >= total) break;
  }
  return { items, total };
}
async function fetchGroups(params, want) {
  const groups = [];
  let total = 0;
  while (groups.length < want) {
    const r = await call('groups?' + query({ ...params, offset: groups.length, limit: Math.min(20, want - groups.length) }));
    total = r.total || 0;
    const chunk = r.groups || [];
    groups.push(...chunk);
    if (!chunk.length || groups.length >= total) break;
  }
  return { groups, total };
}
const drive = (id) => state.drives.find((d) => d.id === id) || { name: 'Removed drive' };
const path = (it) => `${drive(it.source).name}${it.dir ? ' / ' + it.dir.replaceAll('/', ' / ') : ''}`;
const label = (it) => it.name + (it.live ? ' + video' : '') + (it.edited ? ' + edit' : '');
const img = (it, what = 'thumb') => `<img src="/${what}/${it.id}" alt="${esc(it.name)}" loading="lazy" draggable="false" data-pic="${esc(it.name)}">`;
function missingPreview(e) {
  if (e.target.dataset?.pic === undefined) return;
  const d = document.createElement('div'); d.className = 'noimg'; d.textContent = `${e.target.dataset.pic}: no preview`; e.target.replaceWith(d);
}
app.addEventListener('error', missingPreview, true);
$('#viewer').addEventListener('error', missingPreview, true);
const stage = (it) => it.kind === 'video' ? `<video src="/media/${it.id}" poster="/thumb/${it.id}" controls autoplay muted playsinline></video>` : img(it, 'preview');
const offline = (it) => it.offline || (state && !drive(it.source).connected);
const tile = (it, sel, see = true) => `<div class="tile ${sel ? 'sel' : ''} ${offline(it) ? 'off' : ''}" data-id="${it.id}"><button type="button" data-do="pick" aria-pressed="${!!sel}" aria-label="${esc(it.name)}, ${esc(day(it.taken))}" title="${esc(label(it))}, ${size(it.size)}">${img(it)}</button>${it.kind === 'video' ? `<span class="tag">${clock(it.duration || 0)}</span>` : ''}${offline(it) ? '<span class="offbadge">Unplugged</span>' : ''}${see ? '<button type="button" class="view" data-do="open">View</button>' : ''}</div>`;

// ---- drives ----
const KINDS = [['rest', 'Photos'], ['dup', 'Duplicates'], ['shot', 'Screenshots']];
function driveStatus(d) {
  if (d.scan) return `${esc(d.scan.phase)}${d.scan.total ? ` ${n(d.scan.done)}${d.scan.phase === 'Looking for files' ? '' : ' of ' + n(d.scan.total)}` : ''} <button class="link up" type="button" data-do="pause">Pause</button>`;
  if (!d.connected) return 'Not plugged in';
  if (d.error) return `<span class="red-t">${esc(d.error)}</span>`;
  if (d.unreadable) return `<span class="red-t">${some(d.unreadable, 'folder')} could not be read</span>`;
  if (d.scan_state === 'paused') return 'Paused <button class="link up" type="button" data-do="scan">Resume</button>';
  if (d.scan_state === 'failed') return `<span class="red-t">Last scan failed</span> <button class="link up" type="button" data-do="scan">Try again</button>`;
  if (d.scan_state === 'new') return `<button class="link up" type="button" data-do="scan">Read photos</button> or <a class="b up" href="#/folders/${d.id}">choose folders first</a>`;
  if (!d.writable) return '<span class="red-t">Read-only on this Mac</span>';
  return '';
}
function driveCard(d) {
  const mine = KINDS.reduce((a, [k]) => a + d.kinds[k], 0), whole = d.whole && d.total, all = whole ? d.total : mine || 1, other = whole ? Math.max(0, d.used - mine) : 0;
  const part = (b, c, t) => b ? `<i style="width:${100 * b / all}%;background:var(--c-${c})" title="${t}: ${size(b)}"></i>` : '';
  const key = (b, c, t) => b ? `<span><i style="background:var(--c-${c})"></i>${t} ${size(b)}</span>` : '';
  const status = driveStatus(d);
  return `<div class="drive ${ui.only.includes(d.id) ? 'on' : ''} ${d.connected ? '' : 'off'}" data-id="${d.id}">
  <div class="row" style="flex-wrap:nowrap">${ui.rename === d.id ? `<input class="up" type="text" data-change="rename" value="${esc(d.name)}" aria-label="Drive name" style="flex:1;min-width:0">` : `<button class="name" type="button" data-do="only" aria-pressed="${ui.only.includes(d.id)}" title="Click to see only this drive. Drag to reorder.">${esc(d.name)}</button>`}
  <details class="menu" ${ui.menu === d.id ? 'open' : ''}><summary aria-label="More for ${esc(d.name)}">···</summary><div>${ui.removing === d.id ? '<span class="small" style="padding:8px 14px">Takes it off this list and forgets your choices. The photos stay on the drive.</span><button class="btn red" type="button" data-do="remove">Remove</button><button class="btn" type="button" data-do="unmenu">Cancel</button>' : `<a class="btn" href="#/folders/${d.id}">Skip or protect folders</a>${d.connected && !d.scan ? '<button class="btn" type="button" data-do="scan">Check for new photos</button>' : ''}<button class="btn" type="button" data-do="renaming">Rename</button><button class="btn" type="button" data-do="removing">Remove from list</button>`}</div></details></div>
  <div class="bar">${KINDS.map(([k, t]) => part(d.kinds[k], k, t)).join('')}${part(other, 'other', 'Other files')}</div>
  <div class="keys">${KINDS.map(([k, t]) => key(d.kinds[k], k, t)).join('')}${key(other, 'other', 'Other')}</div>
  <div class="small row between"><span class="b">${whole ? `${size(Math.max(0, d.total - d.used))} free of ${size(d.total)}` : d.items ? `${size(mine)} in this folder` : ''}</span><span class="mute">${status ? `${status}${d.items && !d.scan ? ` · ${some(d.items, 'item')}` : ''}` : some(d.items, 'item')}</span></div></div>`;
}
const addPanel = () => !ui.adding ? '' : `<section class="panel">${ui.adding.map((v) => `<div class="row between"><span><b>${esc(v.name)}</b> <span class="small mute">${size(v.total - v.used)} free of ${size(v.total)}</span></span><button class="btn blue" type="button" data-do="addpath" data-path="${esc(v.path)}">Add</button></div>`).join('') || '<p>No new drives are plugged in.</p>'}<div class="row"><button class="btn" type="button" data-do="addpath" data-path="">Choose a folder instead</button><button class="btn plain" type="button" data-do="unadd">Cancel</button></div></section>`;
const driveStrip = () => `<section style="display:flex;flex-direction:column;gap:10px"><div class="drives">${state.drives.map(driveCard).join('')}<button class="new" type="button" data-do="add">Add a drive</button></div>${addPanel()}${state.drives.length > 1 ? '<p class="small mute">Drag to reorder. When a photo is on more than one drive, the first drive keeps it.</p>' : ''}</section>`;
const driveChips = () => !state?.drives.length ? '' : `<div class="chips">${state.drives.map((d) => `<button type="button" class="chip ${ui.only.includes(d.id) ? 'on' : ''}" data-do="only" data-id="${d.id}" aria-pressed="${ui.only.includes(d.id)}">${esc(d.name)}${d.connected ? '' : ' · unplugged'}</button>`).join('')}</div>`;
const emptyState = (title, note, action = '') => `<div class="empty"><h2>${title}</h2>${note ? `<p>${note}</p>` : ''}${action}</div>`;
const moreFoot = (shown, total) => shown < total ? `<div class="more-sentinel" data-more></div><button class="btn" type="button" data-do="more">Show more</button>` : '';
const smartPanel = () => {
  const idx = state.index || {}, clip = idx.clip || {};
  return `<section class="panel"><div class="row between"><div><b>Finding photos</b><div class="small mute">${idx.running ? `${esc(idx.phase)} ${n(idx.done)} of ${n(idx.total)}` : idx.error ? `<span class="red-t">${esc(idx.error)}</span>` : 'Labels, text in photos and place names are read on this Mac after a scan.'}</div></div><div class="row">${idx.running ? '<button class="btn" type="button" data-do="indexpause">Pause</button>' : '<button class="btn" type="button" data-do="indexstart">Read photos</button>'}</div></div>
    <div class="row between"><div><b>Natural-language search</b><div class="small mute">${clip.enabled ? `On. Model ${esc(clip.model || '')}${clip.backend ? ', ' + esc(clip.backend) : ''}.` : `Off. Turning it on downloads about ${esc(clip.download_label || '919 MB')} once. Photos never leave this Mac.`}</div></div>${clip.enabled ? '<button class="btn" type="button" data-do="clipoff">Turn off</button>' : ui.clipAsk ? `<div class="row"><button class="btn blue" type="button" data-do="clipon">Download ${esc(clip.download_label || '919 MB')} and turn on</button><button class="btn" type="button" data-do="clipcancel">Cancel</button></div>` : '<button class="btn" type="button" data-do="clipask">Turn on</button>'}</div></section>`;
};
const reorder = async (ids) => { state.drives.sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id)); paint(); await call('drives/order', { ids }); await refresh(); };

app.addEventListener('pointerdown', (e) => {
  const card = e.target.closest('.drive');
  if (!card || e.button || e.target.closest('.up,.menu,input')) return;
  const x0 = e.clientX, y0 = e.clientY, box = card.getBoundingClientRect(), before = state.drives.map((d) => d.id).join();
  let ghost = null;
  const move = (m) => {
    if (!ghost) {
      if (Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
      dragging = true; document.body.classList.add('dragging');
      ghost = card.cloneNode(true); ghost.classList.add('ghost'); ghost.style.width = box.width + 'px'; document.body.append(ghost); card.classList.add('hold');
    }
    ghost.style.left = box.left + m.clientX - x0 + 'px'; ghost.style.top = box.top + m.clientY - y0 + 'px';
    const over = document.elementFromPoint(m.clientX, m.clientY)?.closest('.drive:not(.hold)');
    if (over) { const all = [...card.parentNode.children]; all.indexOf(over) > all.indexOf(card) ? over.after(card) : over.before(card); }
  };
  const end = guard(async (u) => {
    removeEventListener('pointermove', move); removeEventListener('pointerup', end); removeEventListener('pointercancel', end);
    if (!ghost) return;
    ghost.remove(); card.classList.remove('hold'); document.body.classList.remove('dragging');
    addEventListener('click', (c) => { c.stopPropagation(); c.preventDefault(); }, { capture: true, once: true }); // the drop is not a click
    setTimeout(() => { dragging = false; }, 0);
    const ids = [...app.querySelectorAll('.drive')].map((c) => +c.dataset.id);
    if (u.type === 'pointerup' && ids.join() !== before) { dragging = false; await reorder(ids); } else paint();
  });
  addEventListener('pointermove', move); addEventListener('pointerup', end); addEventListener('pointercancel', end);
});

// ---- actions shared by every page ----
const idOf = (el) => +el.closest('[data-id]').dataset.id;
const closeMenus = () => { ui.menu = ui.removing = null; };
const acts = {
  async undo() { const r = await call('undo', {}); say(r.changed ? `Undid ${some(r.changed, 'change')}` : 'Nothing to undo'); await refresh(); },
  async scan(el) { closeMenus(); paint(); await call('scan', { id: idOf(el) }); await refresh(); },
  async pause(el) { await call('pause', { id: idOf(el) }); },
  async add() { ui.adding = ui.adding ? null : (await call('volumes')).filter((v) => !v.added); paint(); },
  unadd() { ui.adding = null; paint(); },
  async addpath(el) {
    let p = el.dataset.path;
    if (!p) { say('Choose a folder in the window that opens'); p = (await call('drives/pick', {})).path; }
    if (!p) return;
    await call('drives/add', { path: p }); ui.adding = null; await refresh();
  },
  renaming(el) { ui.rename = idOf(el); closeMenus(); paint(); const i = $('.drive input'); i.focus(); i.select(); },
  async rename(el) { const id = ui.rename; ui.rename = null; if (id) { await call('drives/rename', { id, name: el.value }); await refresh(); } },
  removing(el) { ui.removing = idOf(el); paint(); },
  unmenu() { closeMenus(); paint(); },
  async remove(el) { const id = idOf(el); closeMenus(); await call('drives/remove', { id }); ui.only = ui.only.filter((x) => x !== id); await refresh(); },
};
document.addEventListener('click', guard(async (e) => {
  const sum = e.target.closest('.menu summary');
  if (sum) { e.preventDefault(); const id = idOf(sum); ui.removing = null; ui.menu = ui.menu === id ? null : id; return paint(); }
  const el = e.target.closest('[data-do]');
  if (ui.menu && !e.target.closest('.menu')) { closeMenus(); if (!el) paint(); }
  if (!el) return;
  const fn = view?.acts?.[el.dataset.do] || acts[el.dataset.do];
  if (fn) await fn(el, e);
}));
document.addEventListener('change', guard(async (e) => { const el = e.target.closest('[data-change]'); if (el) await (view.acts?.[el.dataset.change] || acts[el.dataset.change])(el, e); }));
document.addEventListener('focusout', (e) => { if (ui.rename && e.target.dataset?.change === 'rename') setTimeout(() => { if (ui.rename) { ui.rename = null; paint(); } }, 200); });
document.addEventListener('keydown', guard(async (e) => {
  if (e.target.dataset?.change === 'rename') { if (e.key === 'Escape') { ui.rename = null; paint(); } if (e.key === 'Enter') e.target.blur(); return; }
  if (looking) return viewerKey(e);
  if (e.target === $('#q') && e.key === 'Escape') {
    e.preventDefault(); ui.q = ''; $('#q').value = ''; $('#q').blur();
    if (location.hash === '#/search') location.hash = '#/library'; else await refresh();
    return;
  }
  if (e.key === '/' && !/^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName)) { e.preventDefault(); $('#q').focus(); return; }
  if (e.metaKey || e.ctrlKey || e.altKey || /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName)) return;
  if (e.key === 'Escape' && ui.menu) { closeMenus(); return paint(); }
  if (e.shiftKey && /^Arrow(Left|Right)$/.test(e.key) && e.target.matches?.('.drive .name')) { // reorder without a mouse
    e.preventDefault();
    const ids = state.drives.map((d) => d.id), i = ids.indexOf(idOf(e.target)), j = i + (e.key === 'ArrowLeft' ? -1 : 1);
    if (j >= 0 && j < ids.length) { [ids[i], ids[j]] = [ids[j], ids[i]]; await reorder(ids); }
    return;
  }
  if (e.key.toLowerCase() === 'z') { e.preventDefault(); return acts.undo(); }
  await view?.key?.(e);
}));

// ---- map ----
// A small map: photos grouped into pins, with OpenStreetMap streets behind them once turned on.
class PhotoMap {
  constructor(moved) {
    this.moved = moved; this.z = 2; this.lon = 0; this.lat = 25; this.points = []; this.wheel = 0;
    const el = this.el = document.createElement('div'); el.className = 'map';
    el.innerHTML = '<div class="tiles"></div><div class="pins"></div><div class="zoom"><button class="btn" type="button" aria-label="Zoom in">+</button><button class="btn" type="button" aria-label="Zoom out">−</button></div><div class="over"></div>';
    const [a, b] = el.querySelectorAll('.zoom button'); a.onclick = () => this.zoom(1); b.onclick = () => this.zoom(-1);
    el.addEventListener('wheel', (e) => { e.preventDefault(); this.wheel += e.deltaY; if (Math.abs(this.wheel) > 40) { const r = el.getBoundingClientRect(); this.zoom(this.wheel < 0 ? 1 : -1, e.clientX - r.left, e.clientY - r.top); this.wheel = 0; } }, { passive: false });
    el.addEventListener('pointerdown', (e) => {
      if (e.button || e.target.closest('button,.streets,.credit')) return;
      let [x, y] = [e.clientX, e.clientY];
      const move = (m) => { const [cx, cy] = this.xy(this.lon, this.lat); this.at(cx - (m.clientX - x), cy - (m.clientY - y)); [x, y] = [m.clientX, m.clientY]; this.draw(); };
      const up = () => { removeEventListener('pointermove', move); removeEventListener('pointerup', up); this.settle(); };
      addEventListener('pointermove', move); addEventListener('pointerup', up);
    });
    this.size = new ResizeObserver(() => { if (el.isConnected && el.clientWidth) { if (this.want) { const w = this.want; this.want = null; this.fit(w); } this.draw(); } }); this.size.observe(el);
  }
  get world() { return 256 * 2 ** this.z; }
  xy(lon, lat) { const s = Math.sin(lat * Math.PI / 180); return [(lon + 180) / 360 * this.world, (0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)) * this.world]; }
  back(x, y) { return [x / this.world * 360 - 180, Math.atan(Math.sinh(Math.PI * (1 - 2 * y / this.world))) * 180 / Math.PI]; }
  at(x, y) { const [lon, lat] = this.back(x, y); this.lon = Math.max(-180, Math.min(180, lon)); this.lat = Math.max(-80, Math.min(80, lat)); }
  box() { const [cx, cy] = this.xy(this.lon, this.lat), w = this.el.clientWidth / 2, h = this.el.clientHeight / 2, [a, d] = this.back(cx - w, cy - h), [c, b] = this.back(cx + w, cy + h); return [a, b, c, d]; }
  zoom(by, px = this.el.clientWidth / 2, py = this.el.clientHeight / 2) {
    const z = Math.max(1, Math.min(18, this.z + by)); if (z === this.z) return;
    const dx = px - this.el.clientWidth / 2, dy = py - this.el.clientHeight / 2, [cx, cy] = this.xy(this.lon, this.lat), k = 2 ** (z - this.z);
    this.z = z; this.at((cx + dx) * k - dx, (cy + dy) * k - dy); this.draw(); this.settle();
  }
  fit(e) {
    if (!this.el.clientWidth) { this.want = e; return; }
    for (this.z = 15; this.z > 1; this.z--) { const [a, b] = this.xy(e.west, e.north), [c, d] = this.xy(e.east, e.south); if (c - a < this.el.clientWidth - 120 && d - b < this.el.clientHeight - 120) break; }
    const [a, b] = this.xy(e.west, e.north), [c, d] = this.xy(e.east, e.south); this.at((a + c) / 2, (b + d) / 2); this.draw(); this.settle();
  }
  settle() { clearTimeout(this.timer); this.timer = setTimeout(guard(() => this.moved()), 200); }
  draw() {
    const el = this.el, w = el.clientWidth, h = el.clientHeight, [cx, cy] = this.xy(this.lon, this.lat), left = cx - w / 2, top = cy - h / 2, tiles = $('.tiles', el), count = 2 ** this.z;
    if (ui.streets) {
      const want = new Set();
      for (let x = Math.floor(left / 256); x * 256 < left + w; x++) for (let y = Math.max(0, Math.floor(top / 256)); y * 256 < top + h && y < count; y++) {
        const k = `${this.z}/${x}/${y}`; want.add(k);
        let t = tiles.querySelector(`[data-k="${k}"]`);
        if (!t) { t = new Image(); t.dataset.k = k; t.alt = ''; t.draggable = false; t.src = `https://tile.openstreetmap.org/${this.z}/${((x % count) + count) % count}/${y}.png`; tiles.append(t); }
        t.style.left = Math.round(x * 256 - left) + 'px'; t.style.top = Math.round(y * 256 - top) + 'px';
      }
      for (const t of [...tiles.children]) if (!want.has(t.dataset.k)) t.remove();
    } else tiles.replaceChildren();
    $('.over', el).innerHTML = ui.streets ? '<span class="credit">© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> · <button class="link" type="button" data-do="streets">Turn off streets</button></span>' : '<div class="streets"><span>Streets come from OpenStreetMap. It would see which areas you look at, but never your photos.</span><button class="btn blue" type="button" data-do="streets">Show streets</button></div>';
    const pins = $('.pins', el);
    pins.replaceChildren(...this.points.map((p) => {
      const b = document.createElement('button'), [x, y] = this.xy(p.lon, p.lat); b.type = 'button'; b.className = 'pin'; b.style.left = x - left + 'px'; b.style.top = y - top + 'px';
      b.setAttribute('aria-label', `${some(p.n, 'item')} here, zoom in`); b.innerHTML = `<img src="/thumb/${p.id}" alt="" draggable="false">${p.n > 1 ? `<b>${n(p.n)}</b>` : ''}`;
      b.onclick = () => { this.lon = p.lon; this.lat = p.lat; this.z = Math.min(17, this.z + 2); this.draw(); this.settle(); }; return b;
    }));
  }
}

// ---- main page ----
const PILES = [['dup', 'Duplicates'], ['sim', 'Similar'], ['shot', 'Screenshots'], ['rest', 'Everything else']];
const MODES = { dup: [['grid', 'Copies'], ['folders', 'Folders'], ['one', 'One at a time']], sim: [['grid', 'Copies'], ['one', 'One at a time']], shot: [['grid', 'Grid'], ['map', 'Map'], ['one', 'One at a time']], rest: [['grid', 'Grid'], ['map', 'Map'], ['one', 'One at a time']] };
function main() {
  const v = { items: [], groups: [], total: 0, sel: new Set(), all: false, last: null, skipped: new Set(), start: null, cameras: [], map: null, ext: null };
  if (!MODES[ui.pile].some(([m]) => m === ui.mode)) ui.mode = 'grid';
  const now = () => ui.mode === 'map' && v.map?.el.clientWidth ? { ...filter(), box: v.map.box() } : filter();
  const drawPins = async () => { const w = 70 * 360 / v.map.world, b = v.map.box(), px = (b[2] - b[0]) * 0.2, py = (b[3] - b[1]) * 0.2; v.map.points = await call('points?' + query({ pile: ui.pile, cell: w, filter: { ...filter(), box: [b[0] - px, b[1] - py, b[2] + px, b[3] + py] } })); v.map.draw(); };
  v.load = async (more) => {
    const p = { pile: ui.pile, sort: ui.sort, filter: now() };
    if (ui.showFilters) v.cameras = await call('cameras?' + query({ pile: ui.pile }));
    if (ui.mode === 'folders') return;
    if (ui.mode === 'one') {
      const r = await call('items?' + query({ ...p, limit: 30 + v.skipped.size })); v.items = r.items; v.total = r.total;
      if (v.start) { const s = v.start; v.items = [s, ...v.items.filter((i) => i.id !== s.id)]; }
      return;
    }
    if (ui.pile === 'dup' || ui.pile === 'sim') {
      const g = await fetchGroups(p, more ? v.groups.length + 20 : Math.max(20, v.groups.length)); v.groups = g.groups; v.total = g.total; v.items = g.groups.flatMap((x) => x.items); return;
    }
    if (ui.mode === 'map') {
      v.ext = await call('extent?' + query({ pile: ui.pile, filter: filter() }));
      if (!v.map) { v.map = new PhotoMap(async () => { await refresh(); }); if (v.near) { v.map.lon = v.near.lon; v.map.lat = v.near.lat; v.map.z = 14; v.near = null; } else if (v.ext.n) v.map.want = v.ext; paint(); if (v.map.want && v.map.el.clientWidth) { const w = v.map.want; v.map.want = null; v.map.fit(w); } }
      if (!v.map.el.clientWidth) { v.items = []; return; }
      await drawPins(); p.filter = now();
    }
    const r = await fetchPages('items', p, more ? v.items.length + 120 : Math.max(120, v.items.length));
    v.items = r.items; v.total = r.total;
    const here = new Set(v.items.map((i) => i.id)); v.sel = new Set([...v.sel].filter((i) => here.has(i)));
  };
  v.current = () => v.items.find((i) => !v.skipped.has(i.id));

  const filters = () => { const f = ui.filter; return !ui.showFilters ? '' : `<div class="panel"><div class="filters row">
    <label>Camera<select data-change="set" name="camera">${opts([['', 'Any'], ...v.cameras.map((c) => c.camera ? [c.camera, `${c.camera} (${n(c.n)})`] : ['-', `No camera details (${n(c.n)})`])], f.camera)}</select></label>
    <label>Place<select data-change="set" name="place">${opts([['', 'Any'], ['yes', 'Has a location'], ['no', 'No location']], f.place)}</select></label>
    <label>Type<select data-change="set" name="kind">${opts([['', 'Any'], ['photo', 'Photos'], ['video', 'Videos']], f.kind)}</select></label>
    <label>Size<select data-change="set" name="min_size">${opts([['', 'Any'], ['5000000', 'Over 5 MB'], ['50000000', 'Over 50 MB'], ['500000000', 'Over 500 MB']], f.min_size)}</select></label>
    <label>From<input type="date" data-change="set" name="from" value="${esc(f.from || '')}"></label><label>To<input type="date" data-change="set" name="to" value="${esc(f.to || '')}"></label>
    <label>Folder contains<input type="text" data-change="set" name="folder" value="${esc(f.folder || '')}"></label><button class="btn plain" type="button" data-do="clear">Clear</button></div></div>`; };
  const nothing = () => {
    if (v.skipped.size && ui.mode === 'one') return emptyState('Only skipped ones left', 'You can go through them again.', `<button class="btn blue" type="button" data-do="unskip">Go through ${some(v.skipped.size, 'skipped item')}</button>`);
    if (Object.values(ui.filter).some(Boolean) || ui.only.length) return emptyState('Nothing matches', 'Try a wider filter or another drive.', '<button class="btn" type="button" data-do="clear">Clear filters</button>');
    return emptyState(state.drives.some((d) => d.scan) ? 'Still reading your drives' : state.drives.some((d) => d.items) ? 'All done here' : 'No photos yet', state.drives.some((d) => d.scan) ? 'This pile fills in as the scan finishes.' : '');
  };
  const one = () => {
    const it = v.current(); if (!it) return nothing();
    const facts = [day(it.taken), size(it.size), it.width ? `${it.width} × ${it.height}` : '', it.camera || ''].filter(Boolean).join(' · ');
    const copy = ui.pile === 'dup' ? `Also on ${path({ source: it.keeper_source, dir: it.keeper_dir })}${it.safe_extra ? '' : ', but this copy has a part that one lacks'}` : ui.pile === 'sim' ? 'Looks like another photo. Moving it needs the same approval as a photo with no other copy' : it.copies > 1 ? `Delete marks all ${it.copies} copies` : 'Only copy';
    return `<div class="stage ${ui.showFilters ? 'short' : ''}" data-do="aside">${stage(it)}</div><div class="row between"><div class="wrap grow"><b>${esc(label(it))}</b> <span class="mute">${esc(facts)}</span><div class="small mute">${esc(path(it))} · ${esc(copy)}</div></div>${it.lat !== null && ui.pile !== 'dup' ? '<button class="btn" type="button" data-do="where">Show on map</button>' : ''}</div>
    <div class="acts"><button class="btn red" type="button" data-do="del">Delete <kbd>←</kbd></button><button class="btn" type="button" data-do="undo">Undo <kbd>Z</kbd></button><button class="btn" type="button" data-do="skip">Skip <kbd>↓</kbd></button><button class="btn blue" type="button" data-do="keep">Keep <kbd>→</kbd></button></div>`;
  };
  const sets = () => !v.groups.length ? nothing() : `<div class="row between"><span class="mute">${ui.pile === 'sim' ? 'These look alike but are not identical. Click one to keep. Moving another needs approval, like a photo with no other copy.' : 'Click a copy to keep that one instead.'}</span>${ui.pile === 'sim' ? '' : '<button class="btn" type="button" data-do="allextras">Mark all extras</button>'}</div><div>${v.groups.map((g) => {
    const keep = g.items.find((i) => i.id === i.keeper) || g.items[0], clear = g.items.filter((i) => i.is_extra && (ui.pile === 'sim' || i.safe_extra) && !i.decision);
    const each = ui.pile === 'sim' ? `${keep.width || '?'} × ${keep.height || '?'}` : `${size(keep.size)} each`;
    return `<section class="set"><div class="row between"><div class="wrap grow"><h2>${esc(label(keep))}</h2><span class="small mute">${esc(day(keep.taken))} · ${each}</span></div><div class="row"><button class="btn plain" type="button" data-do="keepall" data-key="${g.key}">Keep all</button>${clear.length ? `<button class="btn red" type="button" data-do="${ui.pile === 'sim' ? 'others' : 'extras'}" data-key="${g.key}">Mark ${some(clear.length, ui.pile === 'sim' ? 'other' : 'extra')}</button>` : ''}</div></div>
    <div class="copies">${g.items.map((i) => { const k = i.id === keep.id, t = k ? 'Keep' : i.protected ? 'Protected' : i.decision === 'delete' ? 'Marked to delete' : i.decision === 'keep' ? 'Also kept' : ui.pile === 'sim' ? `Looks alike · ${i.width || '?'} × ${i.height || '?'}` : i.safe_extra ? 'Extra' : 'Extra, with a part the kept copy lacks'; return `<button type="button" class="copy" data-do="choose" data-id="${i.id}" aria-pressed="${k}"><div class="pic ${k ? 'keep' : i.is_extra ? 'del' : ''}">${img(i)}</div><b class="${k ? 'blue-t' : ''}">${t}</b><div class="wrap">${esc(drive(i.source).name)}</div><div class="wrap mute">${esc(i.dir.replaceAll('/', ' / '))}</div></button>`; }).join('')}</div></section>`;
  }).join('')}</div>${moreFoot(v.groups.length, v.total)}`;
  const folders = () => {
    const list = state.folders.filter((f) => !ui.only.length || ui.only.includes(f.source));
    return list.length ? `<div>${list.map((f) => `<div class="folder"><div class="wrap"><h2>${esc(f.dir ? f.dir.split('/').pop() : 'Whole drive')}</h2><span class="small mute">${esc(path(f))}</span></div><div><div class="bar" title="${n(f.clear)} of ${n(f.total)}"><i style="width:${100 * f.clear / f.total}%;background:var(--c-dup)"></i></div><span class="small">${n(f.clear)} of ${n(f.total)} are also on ${esc(drive(f.keeper_source).name)} · ${size(f.bytes)}</span></div><div class="row"><a class="btn" href="#/match/${f.source}/${encodeURIComponent(f.dir)}">Compare</a><button class="btn red" type="button" data-do="markfolder" data-source="${f.source}" data-dir="${esc(f.dir)}">Mark ${n(f.clear)}</button></div></div>`).join('')}</div>` : emptyState('No folders are mostly copies', 'When a folder is mostly duplicates, it shows up here for a side-by-side compare.');
  };
  const grid = () => {
    if (!v.items.length) return ui.mode === 'map' ? '<div class="empty"><h2>No photos in this area</h2></div>' : nothing();
    const byDate = ui.sort !== 'big'; let last = null;
    const count = v.all ? v.total : v.sel.size;
    return `<div><div class="selbar row between">${count ? `<div class="row"><b>${n(count)} selected</b><button class="btn red" type="button" data-do="del">Delete <kbd>D</kbd></button><button class="btn blue" type="button" data-do="keep">Keep <kbd>K</kbd></button><button class="btn plain" type="button" data-do="none">Clear</button></div>` : `<span class="mute">${some(v.total, 'item')}${ui.mode === 'map' ? ' in this area' : ''}</span>`}${v.all ? '' : `<button class="btn" type="button" data-do="all">Select all ${n(v.total)}</button>`}</div>
    <div class="grid ${ui.pile === 'shot' ? 'tall' : ''}">${v.items.map((i) => {
      const m = (i.taken || '').slice(0, 7); let h = '';
      if (byDate && m !== last) { last = m; h = `<div class="month"><h2>${month(m)}</h2><button class="link small" type="button" data-do="month" data-m="${m}">Select</button></div>`; }
      return h + tile(i, v.all || v.sel.has(i.id));
    }).join('')}</div></div>${moreFoot(v.items.length, v.total)}`;
  };
  const map = () => !v.ext?.n ? emptyState('None of these photos have a location', 'The map only shows photos that saved a place.') : `<div id="mapslot"></div>${v.ext.total > v.ext.n ? `<p class="small mute">${some(v.ext.total - v.ext.n, 'item')} without a location ${v.ext.total - v.ext.n === 1 ? "isn't" : "aren't"} on the map.</p>` : ''}${grid()}`;
  v.html = () => {
    if (!state.drives.length) return emptyState('Add a drive to start', 'Reading a drive never changes anything on it.', `<button class="btn blue" type="button" data-do="add">Add a drive</button><div style="width:min(520px,100%);text-align:left">${addPanel()}</div>`);
    const used = Object.values(ui.filter).filter(Boolean).length;
    const body = { one, folders, map }[ui.mode]?.() ?? (ui.pile === 'dup' || ui.pile === 'sim' ? sets() : grid());
    if (ui.mode === 'one') return `<div class="toolbar"><button class="btn" type="button" data-do="back">Back <kbd>Esc</kbd></button><span class="mute">${esc(PILES.find(([id]) => id === ui.pile)?.[1] || '')}</span></div>${body}`;
    return `${driveChips()}<div class="toolbar"><span class="mute">${some(ui.pile === 'dup' || ui.pile === 'sim' ? v.total : v.total, ui.pile === 'dup' || ui.pile === 'sim' ? 'set' : 'item')}</span>
    <div class="row">${ui.mode === 'folders' ? '' : `<select data-change="sort" aria-label="Sort">${opts([['big', 'Biggest first'], ['new', 'Newest first'], ['old', 'Oldest first']], ui.sort)}</select><button class="btn ${ui.showFilters ? 'on' : ''}" type="button" data-do="filters" aria-expanded="${ui.showFilters}">Filters${used ? ` (${used})` : ''}</button>`}<span class="seg">${MODES[ui.pile].map(([m, t]) => `<button class="btn ${ui.mode === m ? 'on' : ''}" type="button" data-do="mode" data-mode="${m}">${t}</button>`).join('')}</span></div></div>
    ${ui.mode === 'folders' ? '' : filters()}${body}`;
  };
  const told = (d, c) => say(`${d === 'keep' ? 'Kept' : 'Marked'} ${n(c)}`);
  const decide = async (decision, body) => {
    const r = await call('decide', { ...body, decision, all_copies: decision === 'delete' && ui.pile !== 'dup' });
    v.sel.clear(); v.all = false; if (ui.mode !== 'one') told(decision, r.changed); await refresh();
  };
  const clean = async () => { v.sel.clear(); v.all = false; v.items = []; v.groups = []; v.skipped.clear(); v.start = null; v.from = null; save(); await refresh(); };
  // Going to one picture remembers the page behind it, so Back, Escape and the browser's back button return to the same spot.
  const enter = () => {
    ui.back = ui.mode; v.from = { items: v.items, total: v.total, sel: new Set(v.sel), all: v.all, y: scrollY };
    ui.mode = 'one'; history.pushState({ one: true }, ''); scrollTo(0, 0);
  };
  v.leave = async () => {
    const f = v.from; v.from = v.start = null; v.skipped.clear();
    ui.mode = MODES[ui.pile].some(([m]) => m === ui.back) ? ui.back : 'grid'; v.items = [];
    if (f) { Object.assign(v, { items: f.items, total: f.total, sel: f.sel, all: f.all }); paint(); scrollTo(0, f.y); } else if (v.map) paint();
    save(); await refresh(); if (f) scrollTo(0, f.y);
  };
  let busy = false;
  const press = (d) => async () => {
    if (busy) return; busy = true;
    try {
      if (ui.mode === 'one') { const c = v.current(); if (c) { if (v.start?.id === c.id) v.start = null; await decide(d, { ids: [c.id] }); } }
      else if (v.all) await decide(d, { pile: ui.pile, filter: now() });
      else if (v.sel.size) await decide(d, { ids: [...v.sel] });
    } finally { busy = false; }
  };
  const marked = async (r) => { told('delete', r.changed); await refresh(); };
  v.acts = {
    del: press('delete'), keep: press('keep'),
    skip() { const c = v.current(); if (c) { v.skipped.add(c.id); return refresh(); } },
    unskip() { v.skipped.clear(); return refresh(); },
    pick(el, e) {
      const id = idOf(el), ids = v.items.map((i) => i.id);
      if (v.all) { v.all = false; v.sel = new Set(ids); }
      if (e.shiftKey && v.last !== null && ids.includes(v.last)) { const [a, b] = [ids.indexOf(v.last), ids.indexOf(id)].sort((x, y) => x - y); ids.slice(a, b + 1).forEach((i) => v.sel.add(i)); } else v.sel.has(id) ? v.sel.delete(id) : v.sel.add(id);
      v.last = id; paint();
    },
    open(el) { const s = v.items.find((i) => i.id === idOf(el)); enter(); v.skipped.clear(); v.start = s; return refresh(); },
    back() { return history.state?.one ? history.back() : v.leave(); },
    aside(el, e) { // a click on the dark space beside a photo closes it
      const i = e.target; if (i.tagName === 'VIDEO') return;
      if (i.tagName === 'IMG' && i.naturalWidth) {
        const b = i.getBoundingClientRect(), k = Math.min(b.width / i.naturalWidth, b.height / i.naturalHeight);
        if (Math.abs(e.clientX - b.left - b.width / 2) <= i.naturalWidth * k / 2 && Math.abs(e.clientY - b.top - b.height / 2) <= i.naturalHeight * k / 2) return;
      }
      return v.acts.back();
    },
    where() { v.near = v.current(); v.map = null; ui.mode = 'map'; return clean(); },
    none() { v.sel.clear(); v.all = false; paint(); }, all() { v.all = true; paint(); },
    month(el) { v.items.filter((i) => (i.taken || '').startsWith(el.dataset.m)).forEach((i) => v.sel.add(i.id)); paint(); },
    choose: async (el) => { await call('keeper', { id: idOf(el), similar: ui.pile === 'sim' }); await refresh(); },
    keepall: async (el) => { const r = await call('keep-all', { key: el.dataset.key }); told('keep', r.changed); await refresh(); },
    extras: async (el) => marked(await call('mark-extras', { keys: [el.dataset.key] })),
    others: async (el) => marked(await call('mark-similar', { key: el.dataset.key })),
    allextras: async () => marked(await call('decide', { pile: 'dup', filter: { ...filter(), safe: true }, decision: 'delete' })),
    markfolder: async (el) => marked(await call('mark-folder', { source: +el.dataset.source, dir: el.dataset.dir })),
    more: async () => { if (v.paging) return; v.paging = true; try { await v.load(true); paint(); } finally { v.paging = false; } },
    pile(el) { ui.pile = el.dataset.pile; if (!MODES[ui.pile].some(([m]) => m === ui.mode)) ui.mode = 'grid'; v.map = null; location.hash = '#/clean/' + ui.pile; return clean(); },
    mode(el) {
      const to = el.dataset.mode; if (to === ui.mode) return;
      if (to === 'one') { enter(); v.sel.clear(); v.all = false; save(); return refresh(); }
      if (ui.mode === 'one' && to === ui.back) return v.acts.back();
      ui.mode = to; v.map = null; return clean();
    },
    sort(el) { ui.sort = el.value; return clean(); },
    only(el) { const id = idOf(el); ui.only = ui.only.includes(id) ? ui.only.filter((x) => x !== id) : [...ui.only, id]; return clean(); },
    filters() { ui.showFilters = !ui.showFilters; return refresh(); },
    set(el) { ui.filter[el.name] = el.value; return clean(); },
    clear() { ui.filter = {}; ui.only = []; return clean(); },
    streets() { ui.streets = !ui.streets; save(); v.map.draw(); },
    async indexpause() { await call('index/pause', {}); await refresh(); },
    async indexstart() { await call('index/start', {}); await refresh(); },
    clipask() { ui.clipAsk = true; paint(); },
    clipcancel() { ui.clipAsk = false; paint(); },
    async clipon() { ui.clipAsk = false; await call('clip/enable', {}); await refresh(); },
    async clipoff() { await call('clip/disable', {}); await refresh(); },
  };
  v.key = async (e) => {
    const k = e.key, a = v.acts;
    if (ui.mode === 'one') {
      if (k === 'Escape' && !document.fullscreenElement) return a.back();
      const f = { ArrowLeft: a.del, ArrowRight: a.keep, ArrowDown: a.skip }[k]; if (f) { e.preventDefault(); return f(); }
      const vid = $('.stage video'); if (k === ' ' && vid && e.target.tagName !== 'BUTTON') { e.preventDefault(); vid.paused ? vid.play() : vid.pause(); }
    } else if (v.all || v.sel.size) { if (k === 'd' || k === 'Delete' || k === 'Backspace') return a.del(); if (k === 'k') return a.keep(); if (k === 'Escape') return a.none(); }
  };
  return v;
}

// ---- two folders side by side ----
function match(source, dir) {
  const v = { d: null, limit: 60 };
  v.load = async () => { v.d = await call('folder?' + query({ source, dir, limit: v.limit })); };
  v.html = () => {
    const d = v.d, stay = d.total - d.clear, m = state.folders.find((f) => f.source === source && f.dir === dir), why = { only: 'Only here', kept: 'Stays', protected: 'Protected', copy: 'Identical' };
    return `<div><a class="small b" href="#/clean/dup">Back to folders</a></div><div class="row between"><div class="grow wrap"><h1>${esc(dir ? dir.split('/').pop() : drive(source).name)}</h1><p class="mute">${d.clear ? `${n(d.clear)} of ${n(d.total)} are saved elsewhere, ${size(d.bytes)}. ${stay ? `The other ${n(stay)} stay.` : ''}` : 'Nothing left to clear here.'}</p></div>${d.clear ? `<button class="btn red" type="button" data-do="mark">Mark ${some(d.clear, 'copy', 'copies')}</button>` : ''}</div>
    <div><div class="pair small b" style="border:0"><div class="pic-head">${esc(drive(source).name)}</div><span></span><div class="pic-head">${m ? esc(drive(m.keeper_source).name) : ''}</div></div>${d.pairs.map((p) => `<div class="pair"><div class="pic">${img(p.item)}</div><span class="${p.why === 'copy' ? 'mute' : 'blue-t'}">${why[p.why]}</span>${p.keeper ? `<div class="pic" title="${esc(path(p.keeper))}">${img(p.keeper)}</div>` : '<div class="none"></div>'}</div>`).join('')}</div>${d.pairs.length < d.total ? '<button class="btn" type="button" data-do="more">Show more</button>' : ''}`;
  };
  v.acts = { more: async () => { v.limit += 200; await v.load(); paint(); }, mark: async () => { const r = await call('mark-folder', { source, dir }); say(`Marked ${n(r.changed)}`); await refresh(); } };
  return v;
}

// ---- skip or protect folders ----
function folders(sid, dir) {
  const v = { t: null };
  v.load = async () => { v.t = await call('tree?' + query({ source: sid, dir })); };
  v.html = () => {
    const d = drive(sid), link = (x) => `#/folders/${sid}/${encodeURIComponent(x)}`, parts = dir ? dir.split('/') : [];
    return `<div data-id="${sid}" class="row between"><div class="grow wrap"><a class="small b" href="#/drives">Back</a><h1><a href="${link('')}" style="text-decoration:none">${esc(d.name)}</a>${parts.map((p, i) => ` / <a href="${link(parts.slice(0, i + 1).join('/'))}" style="text-decoration:none">${esc(p)}</a>`).join('')}</h1><p class="mute">Skipped folders are ignored. Photos in protected folders are compared, but can never be deleted.</p></div>${d.scan_state === 'new' && !d.scan ? '<button class="btn blue" type="button" data-do="scan">Read photos</button>' : `<span class="mute">${driveStatus(d)}</span>`}</div>
    <div>${v.t.unread ? '<p class="red-t">This folder could not be read.</p>' : ''}${v.t.folders.map((f) => `<div class="line"><a class="grow wrap b" href="${link(f.dir)}">${esc(f.name)}</a><span class="small ${f.unread ? 'red-t' : 'mute'}">${f.unread ? 'Could not be read' : f.items ? some(f.items, 'item') : ''}</span>${f.inherited ? `<span class="small mute">Inside a ${f.inherited === 'skip' ? 'skipped' : 'protected'} folder</span>` : `<select data-change="rule" data-dir="${esc(f.dir)}" aria-label="What to do with ${esc(f.name)}">${opts([['', 'Include'], ['protect', 'Protect'], ['skip', 'Skip']], f.rule)}</select>`}</div>`).join('') || (v.t.unread ? '' : '<p class="mute">No folders in here.</p>')}</div>`;
  };
  v.acts = { async rule(el) { try { const r = await call('rule', { source: sid, dir: el.dataset.dir, rule: el.value || null }); say('Saved'); if (r.rescan) await call('scan', { id: sid }); } finally { await refresh(); } } };
  return v;
}

// ---- to delete ----
function review() {
  const v = { r: null, t: null, shots: true, last: false, sure: false, lastToo: false };
  const CLASSES = [['last', 'No other copy', 'Look these over. Once emptied, they are gone.'], ['last_shot', 'Screenshots with no other copy', ''], ['copy', 'Extra copies', 'Another copy stays. It is checked again before these move.'], ['waiting', 'Waiting for a drive', '']];
  v.load = async () => { v.r = await call('review'); v.t = await call('trash'); };
  v.html = () => {
    const { r, t } = v, j = state.job, busy = j && !j.finished, on = { copy: true, last: v.last, last_shot: v.shots };
    v.ready = Object.keys(on).reduce((a, k) => a + (on[k] ? r[k].count : 0), 0); const bytes = Object.keys(on).reduce((a, k) => a + (on[k] ? r[k].bytes : 0), 0), gone = v.lastToo ? t.ready : t.ready - t.last;
    const job = !j || (j.finished && !j.held_count) ? '' : `<section class="panel"><div class="row between"><b>${esc(j.label)}${j.finished ? ': done' : ''}</b>${busy ? '<button class="btn" type="button" data-do="stop">Stop</button>' : `<span>${n(j.done - j.held_count)} files or items, ${size(j.bytes)}</span>`}</div>${busy ? `<div class="bar"><i style="width:${j.total ? 100 * j.done / j.total : 0}%;background:var(--ink)"></i></div>` : ''}${j.held_count ? `<p class="b">${n(j.held_count)} left alone</p>` : ''}${j.held.slice(0, 50).map((h) => `<div class="small wrap">${esc(h.path)}<br><span class="mute">${esc(h.why)}</span></div>`).join('')}</section>`;
    return `<div class="row between"><div class="grow">${state.piles.marked.count ? `<p class="mute">Moving puts files in a To Delete folder on their own drive. You can still restore them.</p>` : ''}</div>${state.piles.marked.count ? `<button class="btn red" type="button" data-do="move" ${v.ready && !busy ? '' : 'disabled'}>Move ${some(v.ready, 'item')}, ${size(bytes)}</button>` : ''}</div>${job}
    ${t.count ? `<section class="panel"><div class="row between"><div><b>${some(t.count, 'file')} moved, ${size(t.bytes)}</b>${t.waiting ? `<div class="small mute">${n(t.waiting)} on unplugged drives</div>` : ''}</div><div class="row"><button class="btn" type="button" data-do="restore" ${busy ? 'disabled' : ''}>Restore all</button>${v.sure ? '' : `<button class="btn red" type="button" data-do="sure" ${t.ready && !busy ? '' : 'disabled'}>Delete for good</button>`}</div></div>
    ${v.sure ? `<div class="group"><p><b>Permanently delete ${some(gone, 'file')}?</b> This can't be undone, and there is no cloud copy.</p>${t.last ? `<label class="check"><input type="checkbox" data-change="lasttoo" ${v.lastToo ? 'checked' : ''}><span>Include ${some(t.last, 'file')} with no other copy</span></label>` : ''}<div class="row"><button class="btn red" type="button" data-do="empty" ${gone ? '' : 'disabled'}>Yes, delete ${some(gone, 'file')}</button><button class="btn" type="button" data-do="unsure">Cancel</button></div></div>` : ''}
    <details><summary class="small b">Files</summary>${t.items.map((i) => `<div class="line small"><span class="wrap grow">${esc(drive(i.source).name)} / ${esc(i.rel)}${i.last ? ' <b class="red-t">No other copy</b>' : ''}</span><button class="link" type="button" data-do="restoreone" data-t="${i.id}">Restore</button></div>`).join('')}</details></section>` : ''}
    ${CLASSES.filter(([k]) => r[k].count).map(([k, title, note]) => `<section class="group"><div class="row between"><div>${k === 'last' || k === 'last_shot' ? `<label class="check"><input type="checkbox" data-change="${k}" ${on[k] ? 'checked' : ''}><h2>${title}, ${n(r[k].count)}</h2></label>` : `<h2>${title}, ${n(r[k].count)}</h2>`}<span class="small mute">${k === 'waiting' ? `Plug in ${r.need.map((i) => esc(drive(i).name)).join(' and ')}` : note}</span></div><button class="btn plain" type="button" data-do="unmark" data-k="${k}">Unmark all</button></div><div class="grid mini">${r[k].items.map((i) => tile(i, false, false)).join('')}</div>${r[k].count > r[k].items.length ? `<p class="small mute">Showing ${n(r[k].items.length)}.</p>` : ''}</section>`).join('')}
    ${state.piles.marked.count ? '<p class="small mute">Click a photo to unmark it.</p>' : t.count || (j && (!j.finished || j.held_count)) ? '' : emptyState('Nothing marked', 'Mark extras from a cleanup pile, then come back here to move them.')}<p><a class="small b" href="#/log">History</a></p>`;
  };
  const go = (fn) => async (el) => { v.sure = false; await fn(el); await refresh(); };
  v.acts = {
    move: go(async () => { await call('move', { expected: v.ready, allow_last: v.last, allow_shots: v.shots }); v.last = false; }),
    pick: go((el) => call('decide', { ids: [idOf(el)], decision: null })),
    unmark: go((el) => call('decide', { ids: v.r[el.dataset.k].ids, decision: null })),
    last(el) { v.last = el.checked; paint(); }, last_shot(el) { v.shots = el.checked; paint(); }, lasttoo(el) { v.lastToo = el.checked; paint(); },
    restore: go(() => call('restore', {})), restoreone: go((el) => call('restore', { ids: [+el.dataset.t] })), stop: () => call('stop', {}),
    sure() { v.sure = true; v.lastToo = false; paint(); }, unsure() { v.sure = false; paint(); },
    empty: go(() => call('empty', { expected: v.lastToo ? v.t.ready : v.t.ready - v.t.last, allow_last: v.lastToo })),
  };
  return v;
}

function log() {
  const v = { rows: [] };
  v.load = async () => { v.rows = await call('log'); };
  v.html = () => `${v.rows.length ? `<table><thead><tr><th>When</th><th>What</th><th>File</th><th class="num">Size</th></tr></thead><tbody>${v.rows.map((r) => `<tr><td>${esc(r.at.replace('T', ' ').slice(0, 16))}</td><td>${esc(r.action)}</td><td class="wrap">${esc(r.drive)} / ${esc(r.path)}</td><td class="num">${size(r.size)}</td></tr>`).join('')}</tbody></table>` : emptyState('Nothing moved or deleted yet', 'Moves and permanent deletes show up here.')}`;
  return v;
}

// ---- library, search, viewer ----
let looking = null, zoom = 1, panX = 0, panY = 0, dragPan = null;
const libTile = (it, sel) => `<div class="hit"><div class="tile ${sel ? 'sel' : ''} ${offline(it) ? 'off' : ''}" data-id="${it.id}"><button type="button" data-do="look" aria-label="${esc(it.name)}, ${esc(day(it.taken))}" title="${esc(label(it))}, ${size(it.size)}">${img(it)}</button><button type="button" class="heart ${it.fav ? 'on' : ''}" data-do="fav" aria-pressed="${!!it.fav}" aria-label="${it.fav ? 'Remove from favorites' : 'Favorite'}">${it.fav ? '♥' : '♡'}</button><button type="button" class="pickbox" data-do="pick" aria-pressed="${!!sel}" aria-label="Select ${esc(it.name)}">${sel ? '✓' : ''}</button>${it.kind === 'video' ? `<span class="tag">${clock(it.duration || 0)}</span>` : ''}${it.alike ? '<span class="simbadge">Similar</span>' : ''}${offline(it) ? '<span class="offbadge">Unplugged</span>' : ''}</div>${it.why?.length ? `<div class="why">${it.why.map(esc).join(' · ')}</div>` : ''}</div>`;
const libNav = () => '';
const range = (a, b) => { const x = day(a), y = day(b); return x === y ? x : `${x} – ${y}`; };
const shortDay = (t) => t ? new Date(t.slice(0, 10) + 'T12:00').toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric' }) : '';
const shortRange = (a, b) => { const x = shortDay(a), y = shortDay(b); return x === y ? x : `${x} – ${y}`; };
const albumOpts = () => (state.albums || []).map((a) => `<option value="${a.id}">${esc(a.name)}</option>`).join('');
const selBar = (v, extra = '') => v.sel.size ? `<div class="selbar row"><b>${n(v.sel.size)} selected</b><button class="btn" type="button" data-do="favsel">Favorite <kbd>F</kbd></button>${(state.albums || []).length ? `<select data-change="addalbum" aria-label="Add to album"><option value="">Add to album</option>${albumOpts()}</select>` : ''}${extra}<button class="btn plain" type="button" data-do="none">Clear</button></div>` : '';

function libraryView() {
  const v = { timeline: { years: [], total: 0 }, days: {}, cameras: [], io: null, sel: new Set() };
  v.load = async () => {
    v.timeline = await call('timeline?' + query({ filter: filter() }));
    v.days = {};
    if (ui.showFilters) v.cameras = await call('cameras?' + query({ pile: 'library', filter: filter() }));
  };
  const filters = () => { const f = ui.filter; return !ui.showFilters ? '' : `<div class="panel"><div class="filters row">
    <label>Camera<select data-change="set" name="camera">${opts([['', 'Any'], ...v.cameras.map((c) => c.camera ? [c.camera, `${c.camera} (${n(c.n)})`] : ['-', `No camera details (${n(c.n)})`])], f.camera)}</select></label>
    <label>Place<select data-change="set" name="place">${opts([['', 'Any'], ['yes', 'Has a location'], ['no', 'No location']], f.place)}</select></label>
    <label>Type<select data-change="set" name="kind">${opts([['', 'Any'], ['photo', 'Photos'], ['video', 'Videos']], f.kind)}</select></label>
    <label>Similar<select data-change="set" name="similar">${opts([['', 'Any'], ['yes', 'Looks like another'], ['no', 'No lookalikes']], f.similar)}</select></label>
    <label>Size<select data-change="set" name="min_size">${opts([['', 'Any'], ['5000000', 'Over 5 MB'], ['50000000', 'Over 50 MB'], ['500000000', 'Over 500 MB']], f.min_size)}</select></label>
    <label>From<input type="date" data-change="set" name="from" value="${esc(f.from || '')}"></label><label>To<input type="date" data-change="set" name="to" value="${esc(f.to || '')}"></label>
    <label>Folder contains<input type="text" data-change="set" name="folder" value="${esc(f.folder || '')}"></label><button class="btn plain" type="button" data-do="clear">Clear</button></div></div>`; };
  const dayName = (d) => d ? new Date(d + 'T12:00').toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric' }) : 'No date';
  v.html = () => {
    if (!state.drives.length) return emptyState('Add a drive to start', 'Reading a drive never changes anything on it.', '<button class="btn blue" type="button" data-do="add">Add a drive</button>');
    const used = Object.values(ui.filter).filter(Boolean).length;
    const years = v.timeline.years || [];
    const body = !years.length ? emptyState(ui.q || Object.values(ui.filter).some(Boolean) || ui.only.length ? 'Nothing matches' : 'No photos yet', ui.q ? 'Try another word, date, or place.' : 'Scan a drive to fill the library.') : `<div class="lib"><div class="years">${years.map((y) => `<section class="year" id="year-${esc(y.year)}"><h1>${esc(y.year)} <span class="mute small">${n(y.count)}</span></h1>${y.months.map((m) => `<section class="monthblock" id="month-${esc(m.month)}"><h2>${month(m.month)}</h2>${m.days.map((d) => {
      const items = v.days[d.day];
      const cols = Math.max(1, Math.floor((app.clientWidth - 180) / 151));
      const rows = Math.ceil(d.count / cols);
      const placeholders = items ? '' : Array.from({ length: Math.min(d.count, cols * 2) }, () => '<div class="tile skel"></div>').join('');
      return `<section class="dayblock" id="day-${esc(d.day)}" data-day="${esc(d.day)}"><h3>${esc(dayName(d.day))} · ${some(d.count, 'item')}</h3><div class="grid" style="min-height:${items ? '0' : Math.min(rows, 2) * 151}px">${items ? items.map((it) => libTile(it, v.sel.has(it.id))).join('') : placeholders}</div></section>`;
    }).join('')}</section>`).join('')}</section>`).join('')}</div>
    <nav class="scrub" aria-label="Jump to a date">${years.map((y) => `<b>${esc(y.year)}</b>${y.months.map((m) => `<button type="button" data-do="jump" data-to="month-${esc(m.month)}">${month(m.month).replace(' ' + y.year, '')} <span class="mute">${n(m.count)}</span></button>`).join('')}`).join('')}</nav></div>`;
    return `${driveChips()}<div class="toolbar"><span class="mute">${ui.q ? `Results for “${esc(ui.q)}” · ${some(v.timeline.total, 'item')}` : `${some(v.timeline.total, 'item')}${ui.only.length === 1 ? ` on ${esc(drive(ui.only[0]).name)}` : ` across ${some(state.drives.length, 'drive')}`}`}</span>
    <button class="btn ${ui.showFilters ? 'on' : ''}" type="button" data-do="filters" aria-expanded="${ui.showFilters}">Filters${used ? ` (${used})` : ''}</button></div>
    ${filters()}${selBar(v)}${body}`;
  };
  const fill = async (day) => {
    if (v.days[day]) return;
    const r = await fetchPages('library', { filter: filter(), day }, 1e9, 500);
    v.days[day] = r.items;
    const box = $(`#day-${CSS.escape(day)} .grid`);
    if (box) { box.style.minHeight = '0'; box.innerHTML = r.items.map((it) => libTile(it, v.sel.has(it.id))).join(''); }
  };
  v.shown = () => {
    v.io?.disconnect();
    v.io = new IntersectionObserver((ents) => { for (const e of ents) if (e.isIntersecting) fill(e.target.dataset.day); }, { rootMargin: '800px' });
    app.querySelectorAll('.dayblock').forEach((el) => v.io.observe(el));
  };
  const clean = async () => { v.days = {}; await refresh(); };
  const ids = () => [...v.sel];
  v.acts = {
    look(el) { return openViewer(idOf(el)); },
    pick(el) { const id = idOf(el); v.sel.has(id) ? v.sel.delete(id) : v.sel.add(id); paint(); },
    none() { v.sel.clear(); paint(); },
    async fav(el) { await call('fav', { id: idOf(el), toggle: true }); await refresh(); },
    async favsel() { if (v.sel.size) { await call('fav', { ids: ids(), on: true }); v.sel.clear(); await refresh(); } },
    async addalbum(el) { if (el.value && v.sel.size) { await call('albums/add', { id: +el.value, ids: ids() }); v.sel.clear(); await refresh(); } },
    jump(el) {
      const node = document.getElementById(el.dataset.to);
      if (node) scrollTo({ top: Math.max(0, node.getBoundingClientRect().top + scrollY - 108) });
    },
    filters() { ui.showFilters = !ui.showFilters; return refresh(); },
    set(el) { ui.filter[el.name] = el.value; return clean(); },
    clear() { ui.filter = {}; ui.only = []; ui.q = ''; $('#q').value = ''; return clean(); },
    only(el) { const id = idOf(el); ui.only = ui.only.includes(id) ? ui.only.filter((x) => x !== id) : [...ui.only, id]; return clean(); },
    async indexpause() { await call('index/pause', {}); await refresh(); },
    async indexstart() { await call('index/start', {}); await refresh(); },
    clipask() { ui.clipAsk = true; paint(); },
    clipcancel() { ui.clipAsk = false; paint(); },
    async clipon() { ui.clipAsk = false; await call('clip/enable', {}); await refresh(); },
    async clipoff() { await call('clip/disable', {}); await refresh(); },
  };
  v.key = async (e) => {
    if (e.key.toLowerCase() === 'f') { e.preventDefault(); if (v.sel.size) return v.acts.favsel(); }
    if (e.key === 'Escape' && v.sel.size) { v.sel.clear(); return paint(); }
    if (e.key === 'Escape' && (ui.q || Object.values(ui.filter).some(Boolean))) { ui.filter = {}; ui.q = ''; $('#q').value = ''; return clean(); }
  };
  return v;
}

function card(href, cover, title, sub, count) {
  return `<a class="card" href="${href}"><div class="pic">${cover ? `<img src="/thumb/${cover}" alt="">` : ''}</div><div class="meta"><b>${esc(title)}</b><span class="small mute">${esc(sub)}</span><span class="small">${some(count, 'item')}</span></div></a>`;
}

function eventsView() {
  const v = { trips: [], events: [] };
  v.load = async () => { const r = await call('events'); v.trips = r.trips; v.events = r.events; };
  v.html = () => {
    const block = (title, list, kind) => `<section><h2>${title}</h2>${list.length ? `<div class="cards">${list.map((e) => card(`#/library/event/${e.id}`, e.cover, e.name, shortRange(e.start, e.end), e.count)).join('')}</div>` : emptyState(`No ${kind} yet`, 'They appear after photos are grouped by time and place.')}</section>`;
    return `${block('Trips', v.trips, 'trips')}${block('Events', v.events, 'events')}`;
  };
  return v;
}

function collectionView(kind, id) {
  const v = { items: [], total: 0, sel: new Set(), meta: null, albums: [] };
  const filt = () => {
    const f = { ...filter(), q: '' };
    if (kind === 'favorites') f.fav = 'yes';
    if (kind === 'album') f.album = id;
    if (kind === 'event') f.event = id;
    return f;
  };
  v.load = async () => {
    if (kind === 'event') v.meta = await call('event?' + query({ id }));
    if (kind === 'album') v.albums = (await call('albums')).albums;
    const r = await fetchPages('library', { filter: filt() }, Math.max(PAGE, v.items.length || PAGE));
    v.items = r.items; v.total = r.total;
    v.sel = new Set([...v.sel].filter((i) => v.items.some((x) => x.id === i)));
  };
  v.html = () => {
    const album = (v.albums || state.albums || []).find((a) => a.id === id);
    const title = kind === 'favorites' ? 'Favorites' : kind === 'album' ? (album?.name || v.meta?.name || 'Album') : (v.meta?.name || 'Trip');
    const sub = kind === 'event' && v.meta ? `${range(v.meta.start, v.meta.end)} · ${some(v.total, 'item')}` : some(v.total, 'item');
    const tools = kind === 'album' ? `<div class="row">${ui.renameAlbum === id ? `<input type="text" data-change="renamealbum" value="${esc(title)}" aria-label="Album name">` : `<button class="btn" type="button" data-do="renamealbumask">Rename</button>`}${ui.deletingAlbum === id ? `<span class="small">Delete this album? Photos stay in the library.</span><button class="btn red" type="button" data-do="delalbum">Delete album</button><button class="btn" type="button" data-do="undelalbum">Cancel</button>` : `<button class="btn red" type="button" data-do="delalbumask">Delete album</button>`}</div>` : '';
    const extra = kind === 'album' ? `<button class="btn" type="button" data-do="unalbum">Remove from album</button>` : '';
    const grid = v.items.length ? `<div class="grid">${v.items.map((it) => libTile(it, v.sel.has(it.id))).join('')}</div>${moreFoot(v.items.length, v.total)}` : emptyState(kind === 'favorites' ? 'No favorites yet' : 'Nothing here yet', kind === 'favorites' ? 'Press F or the heart on a photo to favorite it.' : 'Photos in this collection will show up here.');
    return `<div class="row between"><div><a class="small b" href="${kind === 'album' ? '#/library/albums' : kind === 'event' ? '#/library/events' : '#/library'}">Back</a><h1>${esc(title)}</h1><p class="mute">${esc(sub)}</p></div>${tools}</div>${selBar(v, extra)}${grid}`;
  };
  const ids = () => [...v.sel];
  v.acts = {
    look(el) { return openViewer(idOf(el), filt()); },
    pick(el) { const i = idOf(el); v.sel.has(i) ? v.sel.delete(i) : v.sel.add(i); paint(); },
    none() { v.sel.clear(); paint(); },
    async fav(el) { await call('fav', { id: idOf(el), toggle: true }); await refresh(); },
    async favsel() { if (v.sel.size) { await call('fav', { ids: ids(), on: true }); v.sel.clear(); await refresh(); } },
    async addalbum(el) { if (el.value && v.sel.size) { await call('albums/add', { id: +el.value, ids: ids() }); v.sel.clear(); await refresh(); } },
    async more() { const r = await fetchPages('library', { filter: filt() }, v.items.length + PAGE); v.items = r.items; v.total = r.total; paint(); },
    async unalbum() { if (v.sel.size) { await call('albums/remove', { id, ids: ids() }); v.sel.clear(); await refresh(); } },
    renamealbumask() { ui.renameAlbum = id; paint(); const i = $('input[data-change=renamealbum]'); i?.focus(); i?.select(); },
    async renamealbum(el) { ui.renameAlbum = null; await call('albums/rename', { id, name: el.value }); await refresh(); },
    delalbumask() { ui.deletingAlbum = id; paint(); },
    undelalbum() { ui.deletingAlbum = null; paint(); },
    async delalbum() { ui.deletingAlbum = null; await call('albums/delete', { id }); location.hash = '#/library/albums'; },
  };
  v.key = async (e) => {
    if (e.key.toLowerCase() === 'f') { e.preventDefault(); if (v.sel.size) return v.acts.favsel(); }
    if (e.key === 'Escape' && v.sel.size) { v.sel.clear(); paint(); }
  };
  return v;
}

function albumsView() {
  const v = { albums: [] };
  v.load = async () => { v.albums = (await call('albums')).albums; };
  v.html = () => `<form class="row" data-album-create><input type="text" name="name" placeholder="New album name" aria-label="New album name" required><button class="btn blue" type="submit">Create album</button></form>
    ${v.albums.length ? `<div class="cards">${v.albums.map((a) => card(`#/library/album/${a.id}`, a.cover, a.name, 'Album', a.count)).join('')}</div>` : emptyState('No albums yet', 'Create one, then add photos from the library.')}`;
  return v;
}

function onThisDayView() {
  const v = { data: { years: [], total: 0, today: '' }, sel: new Set() };
  v.load = async () => { v.data = await call('onthisday?' + query({ filter: { ...filter(), q: '' } })); };
  v.html = () => {
    const years = v.data.years || [];
    const body = !years.length ? emptyState('No photos from this day in past years', 'When this date comes around, earlier years show up here.') : years.map((y) => `<section class="year"><h1>${esc(y.year)} <span class="mute small">${n(y.count)}</span></h1><div class="grid">${y.items.map((it) => libTile(it, v.sel.has(it.id))).join('')}</div></section>`).join('');
    return `<p class="mute">${esc(day(v.data.today))} in past years · ${some(v.data.total, 'item')}</p>${selBar(v)}${body}`;
  };
  const ids = () => [...v.sel];
  v.acts = {
    look(el) { return openViewer(idOf(el), { ...filter(), q: '', onthisday: true }); },
    pick(el) { const i = idOf(el); v.sel.has(i) ? v.sel.delete(i) : v.sel.add(i); paint(); },
    none() { v.sel.clear(); paint(); },
    async fav(el) { await call('fav', { id: idOf(el), toggle: true }); await refresh(); },
    async favsel() { if (v.sel.size) { await call('fav', { ids: ids(), on: true }); v.sel.clear(); await refresh(); } },
    async addalbum(el) { if (el.value && v.sel.size) { await call('albums/add', { id: +el.value, ids: ids() }); v.sel.clear(); await refresh(); } },
  };
  v.key = async (e) => { if (e.key.toLowerCase() === 'f' && v.sel.size) { e.preventDefault(); return v.acts.favsel(); } };
  return v;
}

let lookFilter = null;
async function openViewer(id, f) {
  lookFilter = f || lookFilter || filter();
  looking = await call('item?' + query({ id, filter: lookFilter }));
  zoom = 1; panX = panY = 0; drawViewer();
}
function closeViewer() { looking = null; lookFilter = null; const box = $('#viewer'); box.hidden = true; box.innerHTML = ''; }
function viewerSay(text, bad) {
  const s = $('#vstatus'); if (!s) return say(text, bad);
  s.hidden = false; s.textContent = text; s.classList.toggle('bad', !!bad);
}
function drawViewer() {
  const it = looking; if (!it) return closeViewer();
  const live = !!it.original, box = $('#viewer'); box.hidden = false;
  const media = it.kind === 'video' && live ? `<video src="/media/${it.id}" poster="/preview/${it.id}" controls autoplay playsinline></video>`
    : `<img src="/${live && it.kind !== 'video' ? 'preview' : 'thumb'}/${it.id}" alt="${esc(it.name)}" draggable="false" data-pic="${esc(it.name)}" style="transform:translate(${panX}px,${panY}px) scale(${zoom})">`;
  const facts = [['Date', day(it.taken)], ['Camera', it.camera || '—'], ['Size', size(it.size)], ['Dimensions', it.width ? `${it.width} × ${it.height}` : '—'], ['Drive', it.drive], ['Path', it.path || it.rel]];
  const alike = (it.alike_items || []).length ? `<div><div class="small mute">Looks like</div><p class="small mute">These look alike but are not identical. Moving one still needs last-copy approval.</p><div class="valike">${it.alike_items.map((o) => `<button type="button" class="alike ${o.id === it.id ? 'on' : ''}" data-v="alike" data-id="${o.id}" title="${esc(o.name)}">${img(o)}<span>${esc(o.name)}${o.keep ? ' · keep' : ''}</span></button>`).join('')}</div><a class="small" href="#/clean/sim" data-v="pile">Open in Similar</a></div>` : '';
  const albums = (it.album_list || []).map((a) => `<a href="#/library/album/${a.id}" data-v="album">${esc(a.name)}</a>`).join(', ') || 'None';
  box.innerHTML = `<div class="vstage">${media}<div class="vbar"><button class="btn" type="button" data-v="close">Close <kbd>Esc</kbd></button><button class="btn" type="button" data-v="prev" ${it.prev ? '' : 'disabled'}>←</button><button class="btn" type="button" data-v="next" ${it.next ? '' : 'disabled'}>→</button><button class="btn" type="button" data-v="zin">+</button><button class="btn" type="button" data-v="zout">−</button><button class="btn" type="button" data-v="fav">${it.fav ? '♥ Favorited' : '♡ Favorite'} <kbd>F</kbd></button></div><div class="vstatus" id="vstatus" hidden></div>${live ? '' : `<div class="vnote">${esc(it.offline_message || `Plug in ${it.drive} to open the original.`)}</div>`}</div>
  <aside class="vside"><h2>${esc(label(it))}</h2>${it.alike ? '<p class="small">Similar photo</p>' : ''}${facts.map(([k, val]) => `<div><div class="small mute">${k}</div><div class="wrap">${esc(val)}</div></div>`).join('')}
  <div><div class="small mute">Albums</div><div class="wrap">${albums}</div></div>
  ${(state.albums || []).length ? `<label class="small mute">Add to album<select data-v="addalbum" aria-label="Add to album">${'<option value="">Choose an album</option>' + albumOpts()}</select></label>` : ''}
  ${(it.album_list || []).length ? `<button class="btn" type="button" data-v="unalbum">Remove from ${esc(it.album_list[0].name)}</button>` : ''}
  ${alike}
  <button class="btn" type="button" data-v="reveal" ${live ? '' : 'disabled'}>Reveal in Finder</button>
  <button class="btn" type="button" data-v="copy" ${live ? '' : 'disabled'}>Copy to Desktop</button>
  <button class="btn" type="button" data-v="share" ${live ? '' : 'disabled'}>Share</button>
  <p class="small mute">Original files are copied, never moved.</p></aside>`;
  bindViewer();
}
function bindViewer() {
  const stage = $('.vstage'); if (!stage) return;
  stage.addEventListener('wheel', (e) => { if (looking?.kind === 'video' && looking.original) return; e.preventDefault(); zoom = Math.max(1, Math.min(8, zoom * (e.deltaY < 0 ? 1.12 : 0.9))); if (zoom === 1) panX = panY = 0; applyZoom(); }, { passive: false });
  stage.addEventListener('pointerdown', (e) => { if (e.target.closest('button,video')) return; dragPan = { x: e.clientX - panX, y: e.clientY - panY }; stage.setPointerCapture(e.pointerId); });
  stage.addEventListener('pointermove', (e) => { if (!dragPan) return; panX = e.clientX - dragPan.x; panY = e.clientY - dragPan.y; applyZoom(); });
  stage.addEventListener('pointerup', () => { dragPan = null; });
}
function applyZoom() { const img = $('#viewer .vstage img'); if (img) img.style.transform = `translate(${panX}px,${panY}px) scale(${zoom})`; }
async function viewerKey(e) {
  if (e.key === 'Escape') { e.preventDefault(); return closeViewer(); }
  if (e.key === 'ArrowLeft' && looking?.prev) { e.preventDefault(); return openViewer(looking.prev); }
  if (e.key === 'ArrowRight' && looking?.next) { e.preventDefault(); return openViewer(looking.next); }
  if (e.key === '+' || e.key === '=') { zoom = Math.min(8, zoom * 1.2); applyZoom(); }
  if (e.key === '-' || e.key === '_') { zoom = Math.max(1, zoom / 1.2); if (zoom === 1) panX = panY = 0; applyZoom(); }
  const vid = $('#viewer video'); if (e.key === ' ' && vid) { e.preventDefault(); vid.paused ? vid.play() : vid.pause(); }
  if (e.key.toLowerCase() === 'f' && looking) { e.preventDefault(); await call('fav', { id: looking.id, toggle: true }); looking = await call('item?' + query({ id: looking.id, filter: lookFilter || filter() })); drawViewer(); await refresh(); }
}
async function shareItem() {
  const it = looking; if (!it?.original) return;
  try {
    const r = await fetch(`/${it.kind === 'video' ? 'media' : 'preview'}/${it.id}`);
    const blob = await r.blob();
    const file = new File([blob], it.name, { type: blob.type || 'application/octet-stream' });
    if (navigator.canShare?.({ files: [file] })) { await navigator.share({ files: [file], title: it.name }); return; }
    if (navigator.share) { await navigator.share({ title: it.name, text: it.path }); return; }
    say('Sharing isn’t available in this browser. Use Reveal in Finder instead.', true);
  } catch (e) { if (e.name !== 'AbortError') say(e.message || 'Could not share.', true); }
}
$('#viewer').addEventListener('click', guard(async (e) => {
  const b = e.target.closest('[data-v]'); if (!b || !looking) return;
  const a = b.dataset.v;
  if (a === 'close') return closeViewer();
  if (a === 'prev' && looking.prev) return openViewer(looking.prev);
  if (a === 'next' && looking.next) return openViewer(looking.next);
  if (a === 'zin') { zoom = Math.min(8, zoom * 1.2); return applyZoom(); }
  if (a === 'zout') { zoom = Math.max(1, zoom / 1.2); if (zoom === 1) panX = panY = 0; return applyZoom(); }
  if (a === 'reveal') { await call('reveal', { id: looking.id }); say('Shown in Finder'); viewerSay('Shown in Finder'); }
  if (a === 'copy') { const r = await call('copy', { id: looking.id }); say(`Copied ${r.name} to the Desktop`); viewerSay(`Copied ${r.name} to the Desktop`); }
  if (a === 'share') return shareItem();
  if (a === 'alike' && b.dataset.id) return openViewer(+b.dataset.id);
  if (a === 'pile') { ui.pile = 'sim'; ui.mode = 'grid'; closeViewer(); location.hash = '#/clean/sim'; }
  if (a === 'fav') { await call('fav', { id: looking.id, toggle: true }); looking = await call('item?' + query({ id: looking.id, filter: lookFilter || filter() })); drawViewer(); await refresh(); }
  if (a === 'unalbum' && looking.album_list?.[0]) { await call('albums/remove', { id: looking.album_list[0].id, ids: [looking.id] }); looking = await call('item?' + query({ id: looking.id, filter: lookFilter || filter() })); drawViewer(); await refresh(); }
  if (a === 'album') closeViewer();
}));
$('#viewer').addEventListener('change', guard(async (e) => {
  const el = e.target.closest('[data-v=addalbum]');
  if (!el || !looking || !el.value) return;
  await call('albums/add', { id: +el.value, ids: [looking.id] });
  looking = await call('item?' + query({ id: looking.id, filter: lookFilter || filter() }));
  drawViewer(); await refresh();
}));

let qTimer;
const applySearch = () => { ui.q = $('#q').value.trim(); if (ui.q && location.hash !== '#/search') location.hash = '#/search'; else if (!ui.q && location.hash === '#/search') location.hash = '#/library'; else refresh(); };
app.addEventListener('submit', guard(async (e) => {
  const form = e.target.closest('[data-album-create]');
  if (!form) return;
  e.preventDefault();
  const name = form.name.value.trim();
  if (!name) return;
  const a = await call('albums/create', { name });
  location.hash = '#/library/album/' + a.id;
}));
$('#search').addEventListener('submit', (e) => { e.preventDefault(); applySearch(); });
$('#q').addEventListener('input', () => { clearTimeout(qTimer); qTimer = setTimeout(applySearch, 220); });

function pageMeta() {
  const hash = location.hash.replace(/^#\/?/, '');
  const [name, a] = hash.split('/');
  if (name === 'search') return ['search', ui.q ? `Search` : 'Search'];
  if (name === 'library' && a === 'events') return ['events', 'Events'];
  if (name === 'library' && a === 'event') return ['events', view?.meta?.name || 'Event'];
  if (name === 'library' && a === 'favorites') return ['favorites', 'Favorites'];
  if (name === 'library' && a === 'albums') return ['albums', 'Albums'];
  if (name === 'library' && a === 'album') {
    const id = +location.hash.split('/')[3];
    const album = (view?.albums || state?.albums || []).find((x) => x.id === id);
    return ['albums', album?.name || 'Album'];
  }
  if (name === 'library' && a === 'onthisday') return ['onthisday', 'On this day'];
  if (name === 'library' || name === '') return ['library', 'Library'];
  if (name === 'clean' || name === '') return [ui.pile, PILES.find(([id]) => id === ui.pile)?.[1] || 'Clean'];
  if (name === 'review') return ['review', 'To Delete'];
  if (name === 'log') return ['log', 'History'];
  if (name === 'drives' || name === 'folders') return ['drives', 'Drives'];
  if (name === 'settings') return ['settings', 'Settings'];
  if (name === 'match') return ['dup', 'Compare folders'];
  return ['library', 'Library'];
}
function paintChrome() {
  if (!state) return;
  const [nav, title] = pageMeta();
  $('#page-title').textContent = title;
  document.querySelectorAll('[data-nav]').forEach((a) => a.classList.toggle('on', a.dataset.nav === nav));
  const fav = $('#nav-fav'); if (fav) fav.textContent = state.favorites ? n(state.favorites) : '';
  for (const id of ['dup', 'sim', 'shot', 'rest']) { const el = $('#nav-' + id); if (el) el.textContent = n(state.piles[id].count); }
  const m = state.piles.marked, t = state.trash.count;
  $('#trash').innerHTML = `To Delete${m.count ? ` <span class="count">${n(m.count)}</span>` : t ? ` <span class="count">${n(t)}</span>` : ''}`;
  $('#undo').hidden = !state.can_undo;
  const scanning = state.drives.find((d) => d.scan);
  const idx = state.index;
  const clipJob = state.clip_job && !state.clip_job.finished;
  const bar = $('#progress'), fill = $('#progress i'), side = $('#side-progress');
  let label = '', pct = 0, on = false;
  if (scanning) { on = true; label = `${scanning.name}: ${scanning.scan.phase}${scanning.scan.total ? ` ${n(scanning.scan.done)} of ${n(scanning.scan.total)}` : ''}`; pct = scanning.scan.total ? 100 * scanning.scan.done / scanning.scan.total : 15; }
  else if (idx?.running) { on = true; label = `${idx.phase}${idx.total ? ` ${n(idx.done)} of ${n(idx.total)}` : ''}`; pct = idx.total ? 100 * idx.done / idx.total : 15; }
  else if (clipJob) { on = true; label = state.clip_job.phase; pct = 40; }
  bar.hidden = !on; if (on) fill.style.width = Math.max(4, Math.min(100, pct)) + '%';
  side.hidden = !on; side.textContent = label;
  const problems = [];
  for (const d of state.drives) {
    if (d.error) problems.push(`${d.name}: ${d.error}`);
    else if (d.unreadable) problems.push(`${d.name}: ${some(d.unreadable, 'folder')} could not be read`);
    else if (!d.connected) problems.push(`${d.name} is unplugged. Thumbnails stay; plug it in to open originals.`);
  }
  if (idx?.error) problems.push(idx.error);
  const banner = $('#banner');
  if (problems.length) { banner.hidden = false; banner.className = problems.some((p) => /could not|error|wrong|fail/i.test(p)) || state.drives.some((d) => d.error || d.unreadable) ? '' : 'note'; banner.textContent = problems.join(' · '); }
  else { banner.hidden = true; banner.textContent = ''; }
}
let moreIo = null;
function watchMore() {
  moreIo?.disconnect();
  const tip = $('[data-more]', app);
  if (!tip || !view?.acts?.more) return;
  moreIo = new IntersectionObserver((ents) => { if (ents.some((e) => e.isIntersecting)) view.acts.more(); }, { rootMargin: '600px' });
  moreIo.observe(tip);
}

function searchView() {
  const v = { items: [], total: 0, sel: new Set() };
  v.load = async () => {
    if (!ui.q) { v.items = []; v.total = 0; return; }
    const r = await fetchPages('library', { filter: filter() }, Math.max(PAGE, v.items.length || PAGE));
    v.items = r.items; v.total = r.total;
    v.sel = new Set([...v.sel].filter((i) => v.items.some((x) => x.id === i)));
  };
  v.html = () => {
    if (!ui.q) return emptyState('Search your photos', 'Try a date, camera, place, filename, album:, or fav.', '');
    if (!v.items.length) return emptyState('No photos match', `Nothing matched “${esc(ui.q)}”.`, '<button class="btn" type="button" data-do="clear">Clear search</button>');
    return `<p class="mute">${some(v.total, 'item')} for “${esc(ui.q)}”</p>${selBar(v)}<div class="grid">${v.items.map((it) => libTile(it, v.sel.has(it.id))).join('')}</div>${moreFoot(v.items.length, v.total)}`;
  };
  const ids = () => [...v.sel];
  v.acts = {
    look(el) { return openViewer(idOf(el)); },
    pick(el) { const id = idOf(el); v.sel.has(id) ? v.sel.delete(id) : v.sel.add(id); paint(); },
    none() { v.sel.clear(); paint(); },
    async fav(el) { await call('fav', { id: idOf(el), toggle: true }); await refresh(); },
    async favsel() { if (v.sel.size) { await call('fav', { ids: ids(), on: true }); v.sel.clear(); await refresh(); } },
    async addalbum(el) { if (el.value && v.sel.size) { await call('albums/add', { id: +el.value, ids: ids() }); v.sel.clear(); await refresh(); } },
    async more() { const r = await fetchPages('library', { filter: filter() }, v.items.length + PAGE); v.items = r.items; v.total = r.total; paint(); },
    clear() { ui.q = ''; $('#q').value = ''; location.hash = '#/library'; },
  };
  v.key = async (e) => {
    if (e.key.toLowerCase() === 'f') { e.preventDefault(); if (v.sel.size) return v.acts.favsel(); }
    if (e.key === 'Escape') { if (v.sel.size) { v.sel.clear(); return paint(); } ui.q = ''; $('#q').value = ''; location.hash = '#/library'; }
  };
  return v;
}

function drivesView() {
  const v = {};
  v.html = () => {
    if (!state.drives.length) return emptyState('Add a drive to start', 'Reading a drive never changes anything on it.', `<button class="btn blue" type="button" data-do="add">Add a drive</button><div style="width:min(520px,100%);text-align:left">${addPanel()}</div>`);
    return `${driveStrip()}<p class="page-lead">Scan never changes files. Unreadable folders are listed on the drive that could not open them.</p>`;
  };
  v.acts = {
    only(el) { const id = idOf(el); ui.only = ui.only.includes(id) ? ui.only.filter((x) => x !== id) : [...ui.only, id]; location.hash = '#/library'; },
    async indexpause() { await call('index/pause', {}); await refresh(); },
    async indexstart() { await call('index/start', {}); await refresh(); },
  };
  return v;
}

function settingsView() {
  const v = {};
  v.html = () => `<div class="settings">${smartPanel()}<section class="panel"><b>Safety</b><p class="page-lead">Files move only after a full re-read of the kept copy. Last copies need a separate approval. Empty asks again. Protected folders cannot be marked or moved.</p></section></div>`;
  v.acts = {
    async indexpause() { await call('index/pause', {}); await refresh(); },
    async indexstart() { await call('index/start', {}); await refresh(); },
    clipask() { ui.clipAsk = true; paint(); },
    clipcancel() { ui.clipAsk = false; paint(); },
    async clipon() { ui.clipAsk = false; await call('clip/enable', {}); await refresh(); },
    async clipoff() { await call('clip/disable', {}); await refresh(); },
  };
  return v;
}

// ---- routing and refresh ----
function paint() {
  if (!state || !view || dragging) return;
  const y = scrollY;
  const vid = $('.stage video', app), keep = vid && { src: vid.getAttribute('src'), t: vid.currentTime };
  const at = document.activeElement?.closest?.('#app [data-do]'), focus = at && [at.dataset.do, at.closest('[data-id]')?.dataset.id], open = !!$('.panel details[open]', app);
  app.innerHTML = view.html();
  const slot = $('#mapslot'); if (slot && view.map) { slot.replaceWith(view.map.el); view.map.draw(); }
  view.shown?.();
  watchMore();
  paintChrome();
  const again = $('.stage video', app); if (again && keep && again.getAttribute('src') === keep.src) again.currentTime = keep.t;
  if (open && $('.panel details', app)) $('.panel details', app).open = true;
  if (focus) (focus[1] ? $(`[data-id="${focus[1]}"] [data-do="${focus[0]}"], [data-id="${focus[1]}"][data-do="${focus[0]}"]`, app) : $(`[data-do="${focus[0]}"]`, app))?.focus({ preventScroll: true });
  scrollTo(0, y);
}
async function refresh() {
  const mine = ++loading, v = view, s = await call('state?' + query({ filter: pileFilter() }));
  if (mine !== loading || v !== view) return;
  state = s; ui.only = ui.only.filter((i) => s.drives.some((d) => d.id === i));
  await v.load?.();
  if (mine === loading && v === view) paint();
  if (looking) {
    try {
      const again = await call('item?' + query({ id: looking.id, filter: lookFilter || filter() }));
      if (again.original !== looking.original || again.offline !== looking.offline) { looking = again; drawViewer(); }
      else looking = again;
    } catch { closeViewer(); }
  }
}
let shown = null;
async function route() {
  shown = location.hash;
  if (!location.hash || location.hash === '#' || location.hash === '#/') {
    history.replaceState(null, '', '#/library');
  }
  const [name, a, ...rest] = location.hash.replace(/^#\/?/, '').split('/'), b = decodeURIComponent(rest.join('/'));
  closeMenus();
  if (name !== 'search' && ui.q) { ui.q = ''; $('#q').value = ''; }
  if (name === 'clean' && a && MODES[a]) ui.pile = a;
  if ((name === 'clean' || name === '') && ui.mode === 'one') ui.mode = 'grid';
  const libraryRoute = () => a === 'events' ? eventsView() : a === 'event' ? collectionView('event', +b || +rest[0]) : a === 'favorites' ? collectionView('favorites') : a === 'albums' ? albumsView() : a === 'album' ? collectionView('album', +b || +rest[0]) : a === 'onthisday' ? onThisDayView() : libraryView();
  view = { match: () => match(+a, b), folders: () => folders(+a, b), review, log, library: libraryRoute, search: searchView, drives: drivesView, settings: settingsView, clean: main }[name]?.() || libraryView();
  app.innerHTML = emptyState('Loading…', '');
  scrollTo(0, 0); await guard(refresh)();
}
addEventListener('hashchange', route);
addEventListener('popstate', guard(async () => { if (location.hash === shown && ui.mode === 'one' && view?.leave) await view.leave(); }));
// Follow reading, moving and drives being plugged in, without disturbing someone mid-click.
let lastSeen = '';
setInterval(async () => {
  if (document.hidden || dragging || !state) return;
  try {
    const s = await call('state?' + query({ filter: pileFilter() })), seen = JSON.stringify([s.drives.map((d) => [d.connected, d.scan, d.scan_state, d.error]), s.job, s.trash, s.index, s.clip_job]);
    if (seen === lastSeen) return;
    const first = !lastSeen; lastSeen = seen;
    if (!first && !/^(INPUT|SELECT|TEXTAREA)$/.test(document.activeElement?.tagName) && !ui.menu) {
      const scanning = s.drives.some((d) => d.scan) || s.index?.running || (s.clip_job && !s.clip_job.finished);
      const live = /^#\/(drives|clean|review|folders)/.test(location.hash);
      if (scanning && state && !live) { state = { ...state, ...s, drives: s.drives, piles: s.piles, index: s.index, clip_job: s.clip_job, library: s.library }; paintChrome(); }
      else await refresh();
    }
  } catch { /* the app is closed or restarting */ }
}, 1500);
route();
