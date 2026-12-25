'use strict';
const $ = (s, el = document) => el.querySelector(s);
const app = $('#app'), dialog = $('#dialog'), toastEl = $('#toast');
const token = $('meta[name=token]').content;
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const n = (x) => Number(x || 0).toLocaleString('en-US');
const some = (x, one, many = one + 's') => `${n(x)} ${x === 1 ? one : many}`;
const size = (b) => b >= 1e9 ? (b / 1e9).toFixed(1) + ' GB' : b >= 1e6 ? (b / 1e6).toFixed(1) + ' MB' : Math.ceil((b || 0) / 1e3) + ' KB';
const day = (t) => t ? new Date(t.slice(0, 10) + 'T12:00').toLocaleDateString('en-US', { month: 'long', day: 'numeric', year: 'numeric' }) : 'No date';
const month = (m) => new Date(m + '-15T12:00').toLocaleDateString('en-US', { month: 'long', year: 'numeric' });
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}`;

let state = null, view = null, loading = 0;
const saved = JSON.parse(localStorage.getItem('photo-cleanup') || '{}');
const ui = Object.assign({ pile: 'dup', mode: 'grid', sort: 'big', off: [], later: [], showFilters: false }, saved, { filter: {} });
const save = () => localStorage.setItem('photo-cleanup', JSON.stringify({ pile: ui.pile, mode: ui.mode, sort: ui.sort, off: ui.off, later: ui.later }));

async function call(path, body) {
  const r = await fetch('/api/' + path, body === undefined ? {} : { method: 'POST', headers: { 'X-Token': token, 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const d = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(d.error || 'The app stopped responding. Reload the page.');
  return d;
}
const query = (o) => Object.entries(o).map(([k, v]) => `${k}=${encodeURIComponent(typeof v === 'object' ? JSON.stringify(v) : v)}`).join('&');
let toastTimer;
function toast(m) { toastEl.textContent = m; toastEl.classList.add('show'); clearTimeout(toastTimer); toastTimer = setTimeout(() => toastEl.classList.remove('show'), 3200); }
const guard = (fn) => async (...a) => { try { return await fn(...a); } catch (e) { toast(e.message); } };

const filter = () => ({ ...ui.filter, sources: ui.off.length && state ? state.drives.filter((d) => !ui.off.includes(d.id)).map((d) => d.id) : null });
const drive = (id) => state.drives.find((d) => d.id === id) || { name: 'Removed drive' };
const place = (it) => `${drive(it.source).name}${it.dir ? ' / ' + it.dir.replaceAll('/', ' / ') : ''}`;
const folderName = (s, d) => d ? d.split('/').pop() : drive(s).name;
const label = (it) => it.name + (it.live ? ' + video' : '') + (it.edited ? ' + edit' : '');
const img = (it, what = 'thumb') => `<img src="/${what}/${it.id}" alt="${esc(it.name)}" loading="lazy" data-pic="${esc(it.name)}">`;
app.addEventListener('error', noPic, true); dialog.addEventListener('error', noPic, true);
function noPic(e) {
  if (e.target.dataset?.pic === undefined) return;
  const d = document.createElement('div'); d.className = 'noimg'; d.textContent = `${e.target.dataset.pic}: no preview`; e.target.replaceWith(d);
}
const tags = (it) => [it.kind === 'video' ? clock(it.duration || 0) : '', it.live ? 'Live' : '', it.edited ? 'Edited' : '', size(it.size)].filter(Boolean).join(' · ');
const tile = (it, sel) => `<div class="tile ${sel ? 'sel' : ''}" data-id="${it.id}"><button type="button" data-do="pick" aria-pressed="${!!sel}" aria-label="Select ${esc(it.name)}, ${esc(day(it.taken))}">${img(it)}</button><span class="tag">${esc(tags(it))}</span><button type="button" class="view" data-do="open">View</button></div>`;
const toDelete = () => state.piles.marked.count ? `<a class="btn red" href="#/review">To Delete: ${some(state.piles.marked.count, 'item')}, ${size(state.piles.marked.bytes)}</a>` : `<a class="btn" href="#/review">To Delete</a>`;
const head = (right = toDelete()) => `<header class="head"><a href="#/">Back to review</a>${right}</header>`;

// ---- actions shared by every page ----
const acts = {
  async undo() { const r = await call('undo', {}); toast(r.changed ? `Undid ${some(r.changed, 'change')}` : 'Nothing to undo'); await refresh(); },
  async scan(el) { await call('scan', { id: +el.dataset.id }); await refresh(); },
  async pause(el) { await call('pause', { id: +el.dataset.id }); toast('Pausing'); },
  open(el) { openViewer(+el.closest('[data-id]').dataset.id); },
  close() { dialog.close(); },
  async add() { await addDrive(); },
};
document.addEventListener('click', guard(async (e) => {
  const el = e.target.closest('[data-do]');
  if (!el) return;
  const fn = view?.acts?.[el.dataset.do] || acts[el.dataset.do];
  if (fn) await fn(el, e);
}));
document.addEventListener('change', guard(async (e) => { const el = e.target.closest('[data-change]'); if (el) await view.acts[el.dataset.change](el, e); }));

document.addEventListener('keydown', guard(async (e) => {
  if (e.metaKey || e.ctrlKey || e.altKey || /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName) || dialog.open) return;
  if (e.key.toLowerCase() === 'z') { e.preventDefault(); return acts.undo(); }
  await view?.key?.(e);
}));

function openViewer(id) {
  const it = (view.items || []).find((i) => i.id === id);
  if (!it) return;
  dialog.className = 'viewer';
  dialog.innerHTML = `<div class="stack"><div class="stage">${stage(it)}</div><div class="row between"><div class="wrap"><b>${esc(label(it))}</b><div class="small mute">${esc(day(it.taken))}, ${size(it.size)}, ${esc(place(it))}</div></div><button class="btn" type="button" data-do="close">Close</button></div></div>`;
  dialog.showModal();
}
dialog.addEventListener('close', () => { dialog.innerHTML = ''; dialog.className = ''; });
const stage = (it) => it.kind === 'video' ? `<video src="/media/${it.id}" poster="/thumb/${it.id}" controls autoplay muted playsinline></video>` : img(it, 'preview');

function ask(html, ok, cls = 'red') {
  return new Promise((done) => {
    dialog.innerHTML = `<form method="dialog">${html}<div class="row" style="justify-content:flex-end"><button class="btn" value="no">Cancel</button><button class="btn ${cls}" value="yes">${esc(ok)}</button></div></form>`;
    dialog.returnValue = 'no';
    const form = $('form', dialog);
    form.addEventListener('submit', (e) => { done(e.submitter?.value === 'yes' ? new FormData(form) : null); });
    dialog.addEventListener('cancel', () => done(null), { once: true });
    dialog.showModal();
  });
}

async function addDrive() {
  const vols = (await call('volumes')).filter((v) => !v.added);
  dialog.innerHTML = `<div class="stack"><h2>Add a drive</h2><p class="mute">Adding and scanning only reads your files. Nothing is changed.</p>
  ${vols.map((v) => `<div class="row between"><span><b>${esc(v.name)}</b><br><span class="small mute">${size(v.total)}, ${size(v.used)} used</span></span><button class="btn blue" type="button" data-path="${esc(v.path)}">Add</button></div>`).join('') || '<p>No new drives are plugged in. Plug one in and open this again, or choose a folder.</p>'}
  <div class="row between" style="border-top:1px solid var(--line);padding-top:16px"><span>Or add just one folder</span><button class="btn" type="button" data-path="">Choose folder</button></div>
  <button class="btn" type="button" data-do="close">Cancel</button></div>`;
  dialog.showModal();
  dialog.querySelectorAll('[data-path]').forEach((b) => b.onclick = guard(async () => {
    let path = b.dataset.path;
    if (!path) { toast('Choose a folder in the window that opens'); path = (await call('drives/pick', {})).path; }
    if (!path) return;
    const r = await call('drives/add', { path });
    dialog.close(); state = await call('state'); location.hash = `#/folders/${r.id}`;
  }));
}

const scanText = (d) => d.scan ? `${d.scan.phase}${d.scan.total ? `, ${n(d.scan.done)}${d.scan.phase === 'Looking for files' ? ' found' : ' of ' + n(d.scan.total)}` : ''}`
  : d.error ? d.error : d.scan_state === 'paused' ? 'Scan paused' : !d.connected ? 'Not plugged in' : d.scan_state === 'new' ? 'Not scanned yet' : d.last_scan ? `Scanned ${day(d.last_scan)}` : '';

// ---- workspace ----
function workspace() {
  const v = { items: [], groups: [], months: {}, total: 0, sel: new Set(), last: null, skipped: new Set(), past: [], done: false };
  const PILES = [['dup', 'Duplicates', 'extra copies'], ['shot', 'Screenshots', 'with recordings'], ['rest', 'Everything else', '']];
  const nice = { dup: 'duplicates', shot: 'screenshots', rest: 'photos' };
  v.load = async (more) => {
    const f = filter(), p = { pile: ui.pile, sort: ui.sort, filter: f };
    if (ui.mode === 'one') v.items = await call('items?' + query({ ...p, limit: 30 + v.skipped.size }));
    else if (ui.pile === 'dup') {
      const g = await call('groups?' + query({ ...p, limit: more ? v.groups.length + 20 : Math.max(20, v.groups.length) }));
      v.groups = g.groups; v.total = g.total; v.items = g.groups.flatMap((x) => x.items);
    } else {
      const want = more ? v.items.length + 120 : Math.max(120, v.items.length);
      v.items = await call('items?' + query({ ...p, limit: Math.min(want, 2000) }));
      v.months = Object.fromEntries((await call('months?' + query(p))).map((m) => [m.month, m.n]));
      const here = new Set(v.items.map((i) => i.id)); v.sel = new Set([...v.sel].filter((i) => here.has(i)));
    }
  };
  v.current = () => v.items.find((i) => !v.skipped.has(i.id));

  const hint = () => {
    const c = state.piles, folder = state.folders.find((f) => !ui.later.includes(`${f.source}:${f.dir}`));
    if (state.drives.some((d) => d.scan)) return '';
    if (folder && ui.mode === 'grid') {
      const k = drive(folder.keeper_source).name;
      return `<section class="banner row between"><div class="grow"><p>Best next step</p><strong>Clear ${some(folder.clear, 'copy', 'copies')} from ${esc(drive(folder.source).name)}</strong><p>${folder.dir ? `Its ${esc(folderName(folder.source, folder.dir))} folder is` : 'It is'} mostly saved on ${esc(k)} already. That frees ${size(folder.bytes)}${folder.total > folder.clear ? `, and the other ${n(folder.total - folder.clear)} stay` : ''}.</p></div><div class="row"><a class="btn white" href="#/match/${folder.source}/${encodeURIComponent(folder.dir)}">Compare the folders</a><button class="btn ghost" type="button" data-do="later" data-key="${esc(`${folder.source}:${folder.dir}`)}">Not now</button></div></section>`;
    }
    const next = c.dup.count ? 'dup' : c.shot.count ? 'shot' : c.rest.count ? 'rest' : null;
    if (!next || next === ui.pile || c[ui.pile].count) return '';
    const text = { dup: 'compare the extra copies', shot: 'pick the few screenshots worth keeping', rest: 'go through everything else' }[next];
    return `<section class="banner row between"><div class="grow"><p>Best next step</p><strong>Next, ${text}</strong><p>${some(c[next].count, 'item')} left</p></div><button class="btn white" type="button" data-do="pile" data-pile="${next}">Start</button></section>`;
  };
  const filters = () => !ui.showFilters ? '' : `<div class="filters row">
    <label>Folder contains <input type="text" data-change="set" name="folder" value="${esc(ui.filter.folder || '')}"></label>
    <label>From <input type="date" data-change="set" name="from" value="${esc(ui.filter.from || '')}"></label>
    <label>To <input type="date" data-change="set" name="to" value="${esc(ui.filter.to || '')}"></label>
    <label>Type <select data-change="set" name="kind">${[['', 'Any'], ['photo', 'Photos'], ['video', 'Videos']].map(([a, b]) => `<option value="${a}" ${ui.filter.kind === a ? 'selected' : ''}>${b}</option>`).join('')}</select></label>
    <label>Size <select data-change="set" name="min_size">${[['', 'Any'], ['5000000', 'Over 5 MB'], ['50000000', 'Over 50 MB'], ['500000000', 'Over 500 MB']].map(([a, b]) => `<option value="${a}" ${ui.filter.min_size === a ? 'selected' : ''}>${b}</option>`).join('')}</select></label>
    <button class="btn" type="button" data-do="clear">Clear filters</button></div>`;
  const one = () => {
    const it = v.current();
    if (!it) return done();
    const copy = ui.pile === 'dup' ? `The same photo is kept on ${place({ source: it.keeper_source, dir: it.keeper_dir })}.${it.safe_extra ? '' : ' This copy has an extra part, such as a Live video, that the kept one lacks.'}`
      : it.copies > 1 ? `Delete marks all ${it.copies} copies.` : 'Only copy.';
    return `<div class="stage">${stage(it)}</div><div class="row between"><div class="wrap grow"><b>${esc(label(it))}</b>, ${esc(day(it.taken))}, ${size(it.size)}<div class="small mute">${esc(place(it))}. ${esc(copy)}</div></div></div>
    <div class="acts"><button class="btn red" type="button" data-do="del">Delete <kbd>←</kbd></button><button class="btn" type="button" data-do="undo">Undo <kbd>Z</kbd></button><button class="btn" type="button" data-do="skip">Skip <kbd>↓</kbd></button><button class="btn blue" type="button" data-do="keep">Keep <kbd>→</kbd></button></div>`;
  };
  const done = () => {
    const filtered = Object.values(ui.filter).some(Boolean) || ui.off.length;
    if (v.skipped.size && ui.mode === 'one') return `<div class="empty"><h2>You've reached the ones you skipped</h2><button class="btn blue" type="button" data-do="unskip">Go through ${some(v.skipped.size, 'skipped item')}</button></div>`;
    return `<div class="empty"><h2>${filtered ? 'Nothing matches these filters' : `No ${nice[ui.pile]} left to review`}</h2>${filtered ? '<button class="btn" type="button" data-do="clear">Clear filters</button>' : ''}</div>`;
  };
  const sets = () => !v.groups.length ? done() : v.groups.map((g) => {
    const keep = g.items.find((i) => i.id === i.keeper) || g.items[0], clear = g.items.filter((i) => i.is_extra && i.safe_extra && !i.decision);
    const spots = new Set(g.items.map((i) => i.source)).size;
    return `<section class="set"><div class="row between"><div class="wrap grow"><h2>${esc(label(keep))}</h2><div class="small mute">${esc(day(keep.taken))}, ${size(keep.size)}, ${g.items.length} copies on ${some(spots, 'drive')}</div></div><div class="row"><a class="btn" href="#/compare/${g.key}">Compare</a>${clear.length ? `<button class="btn red" type="button" data-do="extras" data-key="${g.key}">Mark ${some(clear.length, 'extra')}</button>` : ''}</div></div>
    <div class="copies">${g.items.map((i) => { const [c, t] = verb(i, keep); return `<div class="copy"><div class="pic ${c}">${img(i)}</div><b class="${c === 'keep' ? 'blue-t' : c === 'del' ? 'red-t' : ''}">${t}</b><div class="wrap">${esc(place(i))}</div></div>`; }).join('')}</div></section>`;
  }).join('') + (v.groups.length < v.total ? `<button class="btn" type="button" data-do="more">Show more, ${n(v.total - v.groups.length)} left</button>` : '');
  const grid = () => {
    if (!v.items.length) return done();
    let last = null;
    const byDate = ui.sort !== 'big', left = state.piles[ui.pile].count;
    return `<div class="selbar row between"><div class="row"><b>${v.sel.size ? some(v.sel.size, 'selected', 'selected') : 'Click photos to select them'}</b>${v.sel.size ? `<button class="btn red" type="button" data-do="del">Delete <kbd>D</kbd></button><button class="btn blue" type="button" data-do="keep">Keep <kbd>K</kbd></button><button class="btn" type="button" data-do="none">Clear</button>` : ''}</div><div class="row"><button class="btn" type="button" data-do="all" data-d="keep">Keep all ${n(left)}</button><button class="btn" type="button" data-do="all" data-d="delete">Delete all ${n(left)}</button></div></div>
    <div class="grid ${ui.pile === 'shot' ? 'tall' : ''}">${v.items.map((i) => {
      const m = (i.taken || '').slice(0, 7); let h = '';
      if (byDate && m !== last) { last = m; h = `<div class="month"><h2>${month(m)}</h2><button class="btn" type="button" data-do="month" data-m="${m}">Select these ${n(v.items.filter((x) => (x.taken || '').startsWith(m)).length)}</button></div>`; }
      return h + tile(i, v.sel.has(i.id));
    }).join('')}</div>${v.items.length < left && v.items.length < 2000 ? `<button class="btn" type="button" data-do="more">Show more, ${n(left - v.items.length)} left</button>` : ''}`;
  };
  v.html = () => {
    if (!state.drives.length) return `<div class="empty" style="min-height:80vh;justify-content:center"><h1 class="big">Clear out old photos</h1><p style="max-width:52ch">Add a drive or a folder of photos. Scanning only reads your files, and nothing is deleted until you review it.</p><button class="btn blue lg" type="button" data-do="add">Add a drive</button></div>`;
    const on = state.drives.filter((d) => !ui.off.includes(d.id)), c = state.piles;
    return `<div class="shell"><aside><div class="logo">Photo cleanup</div><div class="row between"><h2 style="font-size:16px">Drives</h2><a class="small b" href="#/drives">Manage</a></div>
    <div>${state.drives.map((d) => `<label class="drv"><input type="checkbox" data-change="drive" value="${d.id}" ${ui.off.includes(d.id) ? '' : 'checked'}><span><b class="wrap">${esc(d.name)}</b><span>${some(d.items, 'item')}${d.scan || !d.connected || d.scan_state !== 'done' ? '. ' + esc(scanText(d)) : ''}</span></span></label>`).join('')}</div>
    <button class="btn" type="button" data-do="add">Add a drive</button>${state.sample ? '<p class="small mute">These are made-up photos. Click anything. Your own files are not here.</p>' : ''}</aside>
    <main>${hint()}<div class="piles">${PILES.map(([id, name, extra]) => `<button type="button" class="pile ${ui.pile === id ? 'on' : ''}" aria-pressed="${ui.pile === id}" data-do="pile" data-pile="${id}"><b>${name}</b>${c[id].count ? `${n(c[id].count)} left${extra ? ', ' + extra : ''}, ${size(c[id].bytes)}` : 'None left'}</button>`).join('')}</div>
    <div class="row between"><h1>${some(on.length, 'drive')}, ${some(on.reduce((a, d) => a + d.items, 0), 'item')}</h1><div class="row"><label class="small mute">Sort <select data-change="sort">${[['big', 'Biggest first'], ['new', 'Newest first'], ['old', 'Oldest first']].map(([a, b]) => `<option value="${a}" ${ui.sort === a ? 'selected' : ''}>${b}</option>`).join('')}</select></label><button class="btn ${ui.showFilters ? 'on' : ''}" type="button" data-do="filters">Filters</button><button class="btn" type="button" data-do="undo" ${state.can_undo ? '' : 'disabled'}>Undo</button><span class="seg"><button class="btn ${ui.mode === 'grid' ? 'on' : ''}" type="button" data-do="mode" data-mode="grid">Grid</button><button class="btn ${ui.mode === 'one' ? 'on' : ''}" type="button" data-do="mode" data-mode="one">One at a time</button></span></div></div>
    ${filters()}${ui.mode === 'one' ? one() : ui.pile === 'dup' ? sets() : grid()}</main></div>
    <footer class="foot ${c.marked.count ? '' : 'calm'}"><b style="font-size:17px">To Delete: ${c.marked.count ? `${some(c.marked.count, 'item')}, ${size(c.marked.bytes)}` : state.trash.count ? `${some(state.trash.count, 'file')} moved, ${size(state.trash.bytes)}` : 'nothing yet'}</b><a class="btn white" href="#/review">Review and delete</a></footer>`;
  };
  const decide = async (decision, ids) => {
    if (!ids.length) return;
    const r = await call('decide', { ids, decision, all_copies: decision === 'delete' && ui.pile !== 'dup' });
    if (ui.mode === 'grid') { v.sel.clear(); toast(`${decision === 'keep' ? 'Kept' : 'Marked for deletion:'} ${some(r.changed, 'item')}. Press Z to undo`); }
    await refresh();
  };
  const reset = async () => { v.sel.clear(); v.items = []; v.groups = []; v.skipped.clear(); save(); await refresh(); };
  let busy = false;
  const now = (d) => async () => {
    if (ui.mode === 'grid') return decide(d, [...v.sel]);
    if (busy || !v.current()) return;
    busy = true; try { await decide(d, [v.current().id]); } finally { busy = false; }
  };
  v.acts = {
    del: now('delete'), keep: now('keep'),
    skip() { const c = v.current(); if (c) { v.skipped.add(c.id); return refresh(); } },
    unskip() { v.skipped.clear(); return refresh(); },
    pick(el, e) {
      const id = +el.closest('[data-id]').dataset.id, ids = v.items.map((i) => i.id);
      if (e.shiftKey && v.last !== null) { const [a, b] = [ids.indexOf(v.last), ids.indexOf(id)].sort((x, y) => x - y); ids.slice(Math.max(0, a), b + 1).forEach((i) => v.sel.add(i)); } else v.sel.has(id) ? v.sel.delete(id) : v.sel.add(id);
      v.last = id; paint();
    },
    none() { v.sel.clear(); paint(); },
    month(el) { v.items.filter((i) => (i.taken || '').startsWith(el.dataset.m)).forEach((i) => v.sel.add(i.id)); paint(); },
    async all(el) {
      const d = el.dataset.d, f = filter(), c = state.piles[ui.pile].count;
      if (d === 'delete' && !await ask(`<h2>Mark all ${n(c)} for deletion?</h2><p>This covers everything in this pile that matches your filters, including items you haven't scrolled to. Nothing moves until you review it, and you can undo this.</p>`, `Mark ${n(c)}`)) return;
      const r = await call('decide', { pile: ui.pile, filter: f, decision: d, all_copies: d === 'delete' });
      toast(`${d === 'keep' ? 'Kept' : 'Marked for deletion:'} ${some(r.changed, 'item')}. Press Z to undo`); await refresh();
    },
    async extras(el) { const r = await call('mark-extras', { keys: [el.dataset.key] }); toast(`Marked ${some(r.changed, 'extra copy', 'extra copies')}. Press Z to undo`); await refresh(); },
    more: async () => { await v.load(true); paint(); },
    pile(el) { ui.pile = el.dataset.pile; return reset(); },
    mode(el) { ui.mode = el.dataset.mode; return reset(); },
    sort(el) { ui.sort = el.value; return reset(); },
    drive(el) { const id = +el.value; ui.off = el.checked ? ui.off.filter((x) => x !== id) : [...ui.off, id]; return reset(); },
    filters() { ui.showFilters = !ui.showFilters; paint(); },
    set(el) { ui.filter[el.name] = el.value; return reset(); },
    clear() { ui.filter = {}; ui.off = []; return reset(); },
    later(el) { ui.later.push(el.dataset.key); save(); paint(); },
  };
  v.key = async (e) => {
    const k = e.key, a = v.acts;
    if (ui.mode === 'one') {
      const f = { ArrowLeft: a.del, ArrowRight: a.keep, ArrowDown: a.skip }[k];
      if (f) { e.preventDefault(); return f(); }
      const vid = $('.stage video'); if (k === ' ' && vid) { e.preventDefault(); vid.paused ? vid.play() : vid.pause(); }
    } else if (v.sel.size) {
      if (k === 'd' || k === 'Delete' || k === 'Backspace') return a.del();
      if (k === 'k') return a.keep();
      if (k === 'Escape') return a.none();
    }
  };
  return v;
}
function verb(i, keep) {
  if (i.id === keep.id) return ['keep', i.decision === 'delete' ? 'Marked to delete' : 'Keep'];
  if (i.protected) return ['', 'Protected'];
  if (i.decision === 'delete') return ['del', 'Marked to delete'];
  if (i.decision === 'keep') return ['keep', 'Also kept'];
  return i.safe_extra ? ['del', 'Extra copy'] : ['', 'Has an extra part'];
}

// ---- compare one set ----
function compare(key) {
  const v = { items: [], keys: [] };
  v.load = async () => { v.items = (await call('group?' + query({ key }))).items; v.keys = (await call('groups?' + query({ sort: ui.sort, filter: filter(), limit: 200 }))).groups.map((g) => g.key); };
  v.html = () => {
    if (!v.items.length) return head() + '<div class="empty"><h2>These copies are no longer in the library</h2></div>';
    const keep = v.items.find((i) => i.id === i.keeper) || v.items[0], left = v.items.filter((i) => i.is_extra && i.safe_extra && !i.decision), at = v.keys.indexOf(key), k = drive(keep.source);
    const nav = (d, t) => { const x = v.keys[at === -1 ? 0 : at + d]; return x && x !== key ? `<a class="btn" href="#/compare/${x}">${t}</a>` : ''; };
    return head() + `<div class="page"><div class="row between"><div class="grow wrap"><h1 class="big">${esc(label(keep))} has ${some(v.items.length, 'copy', 'copies')}</h1><p>${esc(day(keep.taken))}, ${size(keep.size)}. The photos are identical. Click one to keep it.</p></div><div class="row">${at > 0 ? nav(-1, 'Previous') : ''}${nav(1, 'Next set')}</div></div>
    <div class="cards">${v.items.map((i) => { const [c, t] = verb(i, keep); return `<button type="button" class="card ${c}" data-do="choose" data-id="${i.id}" aria-pressed="${i.id === keep.id}"><span class="pic">${img(i)}</span><span class="b ${c === 'keep' ? 'blue-t' : c === 'del' ? 'red-t' : ''}" style="font-size:17px">${t}</span><span class="wrap"><b>${esc(drive(i.source).name)}</b><br>${esc(i.dir || 'Top folder')}<br>${esc(label(i))}, ${size(i.size)}</span><span>${drive(i.source).connected ? 'Plugged in' : 'Not plugged in'}</span></button>`; }).join('')}</div>
    <section class="banner row between"><div class="grow"><strong>${k.connected ? `Keeping the copy on ${esc(k.name)}` : `Plug in ${esc(k.name)} first`}</strong><p>${k.connected ? 'It is read again in full before any other copy moves.' : 'The kept copy must be checked before the others can move.'}</p></div><div class="row"><button class="btn ghost" type="button" data-do="keepall">Keep all ${v.items.length}</button>${left.length ? `<button class="btn red" type="button" data-do="extras">Mark ${some(left.length, 'extra')}</button>` : ''}<button class="btn ghost" type="button" data-do="undo">Undo</button></div></section></div>`;
  };
  v.acts = {
    choose: async (el) => { await call('keeper', { id: +el.dataset.id }); await refresh(); },
    keepall: async () => { await call('keep-all', { key }); await refresh(); },
    extras: async () => { const r = await call('mark-extras', { keys: [key] }); toast(`Marked ${some(r.changed, 'extra copy', 'extra copies')}`); await refresh(); },
  };
  return v;
}

// ---- compare folders ----
function match(source, dir) {
  const v = { d: null, limit: 60 };
  v.load = async () => { v.d = await call('folder?' + query({ source, dir, limit: v.limit })); };
  v.html = () => {
    const d = v.d, stay = d.total - d.clear, m = state.folders.find((f) => f.source === source && f.dir === dir);
    const why = { only: 'Only here', kept: 'Kept here', protected: 'Protected', copy: 'Identical' };
    const others = state.folders.filter((f) => f !== m).slice(0, 8);
    return head() + `<div class="page"><h1 class="big">${d.clear ? `${n(d.clear)} of ${some(d.total, 'item')} are already saved elsewhere` : 'Nothing left to clear in this folder'}</h1>
    ${d.clear ? `<div><div class="split"><div style="flex:${d.clear} 1 0;background:var(--red)">${some(d.clear, 'copy', 'copies')}, ${size(d.bytes)}</div>${stay ? `<div style="flex:${stay} 1 0;background:var(--blue)"></div>` : ''}</div>${stay ? `<div class="small b blue-t" style="text-align:right;margin-top:6px">${n(stay)} stay where they are</div>` : ''}</div>` : ''}
    <div class="cols"><div><div class="row between" style="padding-bottom:14px"><div class="wrap"><div class="small mute">${esc(drive(source).name)}</div><h2>${esc(dir || 'Whole drive')}</h2></div>${m ? `<div class="wrap" style="text-align:right"><div class="small mute">${esc(drive(m.keeper_source).name)}</div><h2>${esc(m.keeper_dir || 'Top folder')}${m.keeper_folders > 1 ? ` and ${n(m.keeper_folders - 1)} more` : ''}</h2></div>` : ''}</div>
    ${d.pairs.map((p) => `<div class="pair"><div class="pic ${p.why === 'copy' ? 'del' : 'keep'}">${img(p.item)}</div><span class="${p.why === 'copy' ? 'mute' : 'blue-t'}">${why[p.why]}</span>${p.keeper ? `<div class="pic keep">${img(p.keeper)}</div>` : `<div class="none">${p.why === 'only' ? 'No identical copy found' : 'Stays'}</div>`}</div>`).join('')}
    ${d.pairs.length < d.total ? `<button class="btn" type="button" data-do="more">Show more</button>` : ''}</div>
    <aside><section class="panel"><h2>Clear this folder</h2><p>Marks the ${some(d.clear, 'copy', 'copies')} on ${esc(drive(source).name)}. Everything else stays.</p><button class="btn red lg" type="button" data-do="mark" ${d.clear ? '' : 'disabled'}>Mark ${some(d.clear, 'copy', 'copies')}</button><button class="btn" type="button" data-do="undo">Undo</button><p class="small mute">To clear the other side instead, move ${esc(drive(source).name)} up in <a href="#/drives">your drive list</a>.</p></section>
    ${others.length ? `<h2>Other matching folders</h2>${others.map((f) => `<a class="line wrap" style="display:block;color:inherit;text-decoration:none" href="#/match/${f.source}/${encodeURIComponent(f.dir)}"><b>${esc(drive(f.source).name)} / ${esc(f.dir || 'whole drive')}</b><div class="small mute">${n(f.clear)} of ${n(f.total)} saved elsewhere</div></a>`).join('')}` : ''}</aside></div></div>`;
  };
  v.acts = {
    more: async () => { v.limit += 200; await v.load(); paint(); },
    mark: async () => { const r = await call('mark-folder', { source, dir }); toast(`Marked ${some(r.changed, 'copy', 'copies')}. Press Z to undo`); await refresh(); },
  };
  return v;
}

// ---- drives ----
function drives() {
  const v = {};
  v.html = () => head() + `<div class="page"><div class="row between"><div class="grow"><h1 class="big">${some(state.drives.length, 'drive')}, ${n(state.drives.filter((d) => d.connected).length)} plugged in</h1><p style="max-width:62ch;margin-top:8px">When a photo is on several drives, the copy on the highest drive in this list is kept. Move your most trusted drive to the top.</p></div><button class="btn blue lg" type="button" data-do="add">Add a drive</button></div>
  <div>${state.drives.map((d, i) => `<div class="line" data-id="${d.id}"><span class="rank">${i + 1}</span><span style="flex:2 1 200px;min-width:0"><b class="wrap" style="font-size:18px">${esc(d.name)}</b><br><span class="small mute">${some(d.items, 'item')}${d.unreadable ? `, ${n(d.unreadable)} couldn't be read` : ''}</span></span>
  <span style="flex:2 1 180px">${d.total ? `<span class="bar" style="display:block"><i style="width:${Math.round(100 * d.used / d.total)}%"></i></span><span class="small mute">${Math.round(100 * d.used / d.total)}% of ${size(d.total)} used</span>` : ''}</span>
  <span class="b" style="flex:1 1 190px;font-size:15px;color:${d.error ? 'var(--red)' : d.connected ? 'var(--blue)' : 'var(--mute)'}">${esc(scanText(d))}${d.connected && !d.writable ? '<br><span class="red-t">Read-only on this Mac, so photos on it can\'t be moved</span>' : ''}</span>
  <span class="row" style="gap:6px">${d.scan ? `<button class="btn" type="button" data-do="pause" data-id="${d.id}">Pause</button>` : `<button class="btn" type="button" data-do="scan" data-id="${d.id}" ${d.connected ? '' : 'disabled'}>${d.scan_state === 'paused' ? 'Resume' : d.last_scan ? 'Rescan' : 'Scan'}</button>`}<a class="btn" href="#/folders/${d.id}">Folders</a><button class="btn icon" type="button" data-do="up" aria-label="Move ${esc(d.name)} up" ${i ? '' : 'disabled'}>↑</button><button class="btn icon" type="button" data-do="down" aria-label="Move ${esc(d.name)} down" ${i < state.drives.length - 1 ? '' : 'disabled'}>↓</button><button class="btn" type="button" data-do="rename">Rename</button><button class="btn" type="button" data-do="remove">Remove</button></span></div>`).join('')}</div>
  <p class="mute small">Unplugged drives stay in the list. Their last scan is remembered, so you can still compare against them.</p></div>`;
  const id = (el) => +el.closest('[data-id]').dataset.id;
  const shift = (by) => async (el) => { const a = state.drives.map((d) => d.id), i = a.indexOf(id(el)); [a[i], a[i + by]] = [a[i + by], a[i]]; await call('drives/order', { ids: a }); await refresh(); };
  v.acts = {
    up: shift(-1), down: shift(1),
    async rename(el) { const d = drive(id(el)), f = await ask(`<h2>Rename ${esc(d.name)}</h2><input type="text" name="name" value="${esc(d.name)}" aria-label="Name" autofocus><p class="small mute">This only changes the name shown here.</p>`, 'Save', 'blue'); if (f) { await call('drives/rename', { id: d.id, name: f.get('name') }); await refresh(); } },
    async remove(el) { const d = drive(id(el)); if (await ask(`<h2>Remove ${esc(d.name)} from the list?</h2><p>The photos on the drive are not touched. Your keep and delete choices for it are forgotten.</p>`, 'Remove from list')) { await call('drives/remove', { id: d.id }); ui.off = ui.off.filter((x) => x !== d.id); save(); await refresh(); } },
  };
  return v;
}

function folders(sid, dir) {
  const v = { t: null };
  v.load = async () => { v.t = await call('tree?' + query({ source: sid, dir })); };
  v.html = () => {
    const d = drive(sid), up = dir.split('/').slice(0, -1).join('/'), link = (x) => `#/folders/${sid}/${encodeURIComponent(x)}`;
    return `<header class="head"><a href="#/drives">Back to drives</a>${d.scan ? `<span class="row"><b>${esc(scanText(d))}</b><button class="btn" type="button" data-do="pause" data-id="${sid}">Pause</button><a class="btn blue" href="#/">Start reviewing</a></span>` : `<button class="btn blue" type="button" data-do="scan" data-id="${sid}" ${d.connected ? '' : 'disabled'}>${d.last_scan ? 'Rescan' : 'Start scan'}</button>`}</header>
    <div class="page"><div><h1 class="big wrap">${esc(d.name)}${dir ? ' / ' + esc(dir.replaceAll('/', ' / ')) : ''}</h1><p style="margin-top:8px;max-width:64ch">Every folder is scanned unless you skip it. Photos in a protected folder can never be marked or moved, but copies of them elsewhere can be.</p>${d.error ? `<p class="red-t b">${esc(d.error)}</p>` : ''}</div>
    <div>${dir ? `<div class="line"><a href="${link(up)}">Up one folder</a></div>` : ''}${v.t.folders.map((f) => `<div class="line"><a class="grow wrap b" href="${link(f.dir)}">${esc(f.name)}</a><span class="small mute" style="width:130px">${f.items ? some(f.items, 'item') : ''}</span><label class="small mute">${f.inherited ? `Inside a ${f.inherited === 'skip' ? 'skipped' : 'protected'} folder` : `<select data-change="rule" data-dir="${esc(f.dir)}" aria-label="What to do with ${esc(f.name)}">${[['', 'Scan'], ['protect', 'Protect'], ['skip', 'Skip']].map(([a, b]) => `<option value="${a}" ${(f.rule || '') === a ? 'selected' : ''}>${b}</option>`).join('')}</select>`}</label></div>`).join('') || '<p class="mute">No folders in here.</p>'}</div></div>`;
  };
  v.acts = { async rule(el) {
    try { const r = await call('rule', { source: sid, dir: el.dataset.dir, rule: el.value || null }); toast(r.rescan ? 'Saved. Rescan to bring this folder back' : 'Saved'); } finally { await refresh(); }
  } };
  return v;
}

// ---- review and delete ----
function review() {
  const v = { r: null, t: null, items: [], shots: true, last: false };
  v.load = async () => { v.r = await call('review'); v.t = await call('trash'); v.items = v.r.last_items; };
  v.html = () => {
    const r = v.r, t = v.t, j = state.job, wait = r.waiting.count;
    const ready = r.copy.count + (v.shots ? r.last_shot.count : 0) + (v.last ? r.last.count : 0), bytes = r.copy.bytes + (v.shots ? r.last_shot.bytes : 0) + (v.last ? r.last.bytes : 0);
    v.ready = ready;
    const job = j ? `<section class="panel"><div class="row between"><h2>${esc(j.label)}${j.finished ? ': finished' : ''}</h2>${j.finished ? '' : '<button class="btn" type="button" data-do="stop">Stop</button>'}</div><div class="bar"><i style="width:${j.total ? 100 * j.done / j.total : 100}%"></i></div><p>${n(j.done - j.held_count)} done, ${size(j.bytes)}${j.held_count ? `. ${n(j.held_count)} left alone:` : ''}</p>${j.held.slice(0, 50).map((h) => `<div class="small wrap"><b>${esc(h.path)}</b><br>${esc(h.why)}</div>`).join('')}</section>` : '';
    return head('<a class="btn" href="#/log">History</a>') + (state.piles.marked.count ? `<section class="hero"><div class="row between"><div class="grow"><h1>${some(ready, 'item')} ready, ${size(bytes)}</h1><p style="margin-top:10px;font-size:17px;max-width:62ch">They move to a To Delete folder on their own drive, and you can restore them until you empty it.${wait ? ` Another ${n(wait)} wait for ${r.need.map((i) => esc(drive(i).name)).join(' and ')} to be plugged in.` : ''}</p></div><button class="btn white lg" type="button" data-do="move" ${ready && !(j && !j.finished) ? '' : 'disabled'}>Move ${some(ready, 'item')}</button></div></section>` : '')
    + `<div class="page">${job}${state.piles.marked.count || t.count ? '' : '<div class="empty"><h2>Nothing is marked for deletion</h2><a class="btn blue" href="#/">Go review some photos</a></div>'}<div class="cols"><div>${state.piles.marked.count ? `<table><thead><tr><th>Drive</th><th class="num">Items</th><th class="num">Size</th><th>Status</th></tr></thead><tbody>${state.drives.filter((d) => r.drives[d.id]).map((d) => { const x = r.drives[d.id]; return `<tr><td class="b">${esc(d.name)}</td><td class="num">${n(x.count)}</td><td class="num">${size(x.bytes)}</td><td class="b ${x.waiting ? 'mute' : 'blue-t'}">${!d.connected ? 'Waiting, plug in' : !d.writable ? 'Read-only drive' : x.waiting ? `${n(x.waiting)} waiting for another drive` : 'Ready'}</td></tr>`; }).join('')}</tbody></table>` : ''}</div>
    <aside>${r.last.count ? `<section class="panel warn"><h2>${r.last.count === 1 ? 'Check this one' : `Check these ${n(r.last.count)}`}: no other copy will be left</h2><p class="small">There is no cloud copy either. Click one to keep it.</p><div class="mini">${r.last_items.map((i) => tile(i)).join('')}</div>${r.last.count > r.last_items.length ? `<p class="small">Showing the first ${n(r.last_items.length)}.</p>` : ''}<div class="row"><button class="btn" type="button" data-do="keeplast">${r.last.count === 1 ? 'Keep it' : `Keep all ${n(r.last.count)}`}</button><button class="btn ${v.last ? 'on' : 'red'}" type="button" data-do="last" aria-pressed="${v.last}">${v.last ? 'Included, click to leave out' : r.last.count === 1 ? 'Delete it too' : 'Delete these too'}</button></div></section>` : ''}
    ${r.last_shot.count ? `<section class="panel"><label class="check"><input type="checkbox" data-change="shots" ${v.shots ? 'checked' : ''}><span><b>Include ${some(r.last_shot.count, 'screenshot')} and recordings</b><br><span class="small mute">These have no other copy, which is normal for screenshots.</span></span></label></section>` : ''}
    ${t.count ? `<section class="panel"><h2>Already in To Delete</h2><p>${some(t.count, 'file')}, ${size(t.bytes)}${t.waiting ? `. ${n(t.waiting)} are on unplugged drives` : ''}</p><div class="row"><button class="btn" type="button" data-do="restore">Restore all</button><button class="btn red" type="button" data-do="empty" ${t.ready ? '' : 'disabled'}>Empty and free ${size(t.ready_bytes)}</button></div><p class="small mute">Emptying is permanent. There is no cloud copy.</p><details><summary class="b">Show files</summary>${t.items.map((i) => `<div class="line small"><span class="wrap" style="flex:1 1 160px">${esc(drive(i.source).name)} / ${esc(i.rel)}${i.last ? ' <b class="red-t">No other copy found</b>' : ''}</span><button class="btn" type="button" data-do="restoreone" data-t="${i.id}">Restore</button></div>`).join('')}</details></section>` : ''}</aside></div></div>`;
  };
  v.acts = {
    async move() { await call('move', { expected: v.ready, allow_last: v.last, allow_shots: v.shots }); v.last = false; await refresh(); },
    pick: async (el) => { await call('decide', { ids: [+el.closest('[data-id]').dataset.id], decision: 'keep', all_copies: true }); await refresh(); },
    keeplast: async () => { await call('decide', { ids: v.r.last_ids, decision: 'keep' }); v.last = false; await refresh(); },
    last() { v.last = !v.last; paint(); },
    shots(el) { v.shots = el.checked; paint(); },
    restore: async () => { await call('restore', {}); await refresh(); },
    restoreone: async (el) => { await call('restore', { ids: [+el.dataset.t] }); await refresh(); },
    stop: async () => { await call('stop', {}); },
    async empty() {
      const t = v.t, f = await ask(`<h2>Permanently delete ${some(t.ready - t.last, 'file')}?</h2><p>This can't be undone, and there is no cloud copy.</p>${t.last ? `<label class="check"><input type="checkbox" name="last"><span><b>Also delete ${some(t.last, 'file')} with no other copy</b><br><span class="small mute">Leave this off to keep them in To Delete.</span></span></label>` : ''}`, 'Delete for good');
      if (!f) return;
      const all = !!f.get('last');
      await call('empty', { expected: all ? t.ready : t.ready - t.last, allow_last: all }); await refresh();
    },
  };
  return v;
}

function log() {
  const v = { rows: [] };
  v.load = async () => { v.rows = await call('log'); };
  v.html = () => head('') + `<div class="page"><h1 class="big">Everything moved or deleted</h1>${v.rows.length ? `<table><thead><tr><th>When</th><th>What</th><th>File</th><th class="num">Size</th></tr></thead><tbody>${v.rows.map((r) => `<tr><td>${esc(r.at.replace('T', ' '))}</td><td>${esc(r.action)}<br><span class="small mute">${esc(r.detail)}</span></td><td class="wrap">${esc(r.drive)} / ${esc(r.path)}</td><td class="num">${size(r.size)}</td></tr>`).join('')}</tbody></table>` : '<p>Nothing yet.</p>'}</div>`;
  return v;
}

// ---- routing and refresh ----
function paint() {
  if (!state || !view) return;
  const vid = $('.stage video', app), keep = vid && { src: vid.getAttribute('src'), t: vid.currentTime };
  const at = document.activeElement?.closest?.('#app [data-do]'), focus = at && [at.dataset.do, at.closest('[data-id]')?.dataset.id];
  const open = !!$('details[open]', app);
  app.innerHTML = view.html();
  const now = $('.stage video', app);
  if (now && keep && now.getAttribute('src') === keep.src) now.currentTime = keep.t;
  if (open && $('details', app)) $('details', app).open = true;
  if (focus) (focus[1] ? $(`[data-id="${focus[1]}"] [data-do="${focus[0]}"], [data-id="${focus[1]}"][data-do="${focus[0]}"]`, app) : $(`[data-do="${focus[0]}"]`, app))?.focus({ preventScroll: true });
}
async function refresh() {
  const mine = ++loading, v = view;
  const s = await call('state?' + query({ filter: filter() }));
  if (mine !== loading || v !== view) return;
  state = s;
  if (ui.off.some((i) => !s.drives.find((d) => d.id === i))) ui.off = ui.off.filter((i) => s.drives.find((d) => d.id === i));
  await v.load?.();
  if (mine === loading && v === view) paint();
}
async function route() {
  if (dialog.open) dialog.close();
  const [name, a, ...rest] = location.hash.replace(/^#\/?/, '').split('/'), b = decodeURIComponent(rest.join('/'));
  view = { compare: () => compare(a), match: () => match(+a, b), drives, folders: () => folders(+a, b), review, log }[name]?.() || workspace();
  scrollTo(0, 0);
  await guard(refresh)();
}
addEventListener('hashchange', route);
// Follow scans, jobs and drives being plugged in, without disturbing someone mid-click.
let lastSeen = '';
setInterval(async () => {
  if (document.hidden || dialog.open || !state) return;
  try {
    const s = await call('state?' + query({ filter: filter() }));
    const seen = JSON.stringify([s.drives.map((d) => [d.connected, d.scan, d.scan_state, d.error]), s.job, s.trash]);
    if (seen === lastSeen) return;
    const first = !lastSeen; lastSeen = seen;
    if (!first && !/^(INPUT|SELECT)$/.test(document.activeElement?.tagName)) await refresh();
  } catch { /* the app is closed or restarting */ }
}, 1500);
route();
