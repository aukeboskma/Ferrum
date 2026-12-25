// Spreadsheet table for long lists: only the visible rows are in the page, so it stays
// fast with hundreds of thousands of lines.
//
//   const g = new IoGrid(element, {
//     columns: [{ key, title, width, edit, options, suggest, cell(row) }],
//     onEdit(changes),       // [{ index, key, value }]; index >= rows.length = a new row
//     onSelect(), rowClass(row), extraRow: true, onUndo(), onRemove()
//   });
//   g.setRows(rows);  g.refresh();  g.selectedRows()
//
// Keys: arrows, Shift to extend, Enter/F2/typing to edit, Tab, Delete to clear, Ctrl+C/V
// (to and from Excel), Ctrl+D to fill down, Ctrl+A, Ctrl+Z.
(function () {
  'use strict';
  const H = 27;
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));

  const css = document.createElement('style');
  css.textContent = `
    .iog { position:relative; overflow:auto; user-select:none; font-size:13px; } .iog:focus-visible { outline-offset:-2px; }
    .iog-in { position:relative; }
    .iog-head { position:sticky; top:0; z-index:2; display:flex; background:var(--panel); border-bottom:1px solid var(--line); height:${H}px; }
    .iog-head > div { color:var(--muted); font-size:12px; line-height:${H - 1}px; padding:0 8px; position:relative; overflow:hidden; white-space:nowrap; flex:none; cursor:pointer; }
    .iog-head i { position:absolute; right:0; top:0; width:6px; height:100%; cursor:col-resize; border-right:1px solid var(--line); }
    .iog-row { position:absolute; left:0; display:flex; height:${H}px; border-bottom:1px solid var(--line); }
    .iog-row > div { flex:none; padding:0 8px; line-height:${H - 1}px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; border-right:1px solid color-mix(in srgb, var(--line) 50%, transparent); }
    .iog-row > .ro { color:var(--muted); }
    .iog-row > .in { background:color-mix(in srgb, var(--accent) 13%, transparent); }
    .iog-row > .at { box-shadow:inset 0 0 0 2px var(--accent); }
    .iog-row > .bad { color:var(--bad); }
    .iog-row.new > :first-child { box-shadow:inset 3px 0 0 var(--good); }
    .iog-row.chg > :first-child { box-shadow:inset 3px 0 0 var(--chg); }
    .iog-row.del > div { text-decoration:line-through; color:var(--muted); }
    .iog-ed { position:absolute; z-index:3; }
    .iog-ed input, .iog-ed select { width:100%; height:${H}px; border:2px solid var(--accent); border-radius:0; padding:0 6px; font:inherit; }`;
  document.head.appendChild(css);

  class IoGrid {
    constructor(el, opts) {
      this.o = opts; this.el = el; this.rows = [];
      this.a = { r: 0, c: 0 }; this.f = { r: 0, c: 0 }; // anchor and focus of the selection
      this.sort = null;
      el.classList.add('iog'); el.tabIndex = 0;
      el.innerHTML = '<div class="iog-in"><div class="iog-head"></div><div class="iog-body"></div></div>';
      this.inner = el.firstChild; [this.head, this.body] = this.inner.children;
      this.header();
      el.addEventListener('scroll', () => this.draw());
      new ResizeObserver(() => this.draw()).observe(el);
      el.addEventListener('keydown', e => this.key(e));
      el.addEventListener('copy', e => { if (this.ed) return; e.clipboardData.setData('text/plain', this.copyText()); e.preventDefault(); });
      el.addEventListener('paste', e => { if (this.ed) return; this.paste(e.clipboardData.getData('text/plain')); e.preventDefault(); });
      this.body.addEventListener('mousedown', e => {
        const p = this.hit(e); if (!p || e.button) return;
        this.commit(); el.focus({ preventScroll: true });
        this.select(p, e.shiftKey); e.preventDefault();
        const move = m => { const q = this.hit(m); if (q) this.select(q, true); };
        const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up); };
        addEventListener('mousemove', move); addEventListener('mouseup', up);
      });
      this.body.addEventListener('dblclick', () => this.edit());
    }

    count() { return this.rows.length + (this.o.extraRow ? 1 : 0); }

    setRows(rows, keep) {
      this.cancel(); this.rows = rows;
      if (!keep) { this.a = { r: 0, c: 0 }; this.f = { r: 0, c: 0 }; this.el.scrollTop = 0; }
      const last = Math.max(0, this.count() - 1);
      this.a.r = Math.min(this.a.r, last); this.f.r = Math.min(this.f.r, last);
      this.draw(); this.o.onSelect?.();
    }

    refresh() { this.draw(); }

    header() {
      const w = this.o.columns.reduce((s, c) => s + c.width, 0);
      this.inner.style.width = w + 'px';
      this.head.innerHTML = this.o.columns.map((c, i) => `<div data-c="${i}" style="width:${c.width}px" title="${esc(c.tip || '')}">${esc(c.title)}${this.sort?.c === i ? (this.sort.d > 0 ? ' ▲' : ' ▼') : ''}<i></i></div>`).join('');
      this.head.querySelectorAll('div').forEach(d => {
        const col = this.o.columns[+d.dataset.c];
        d.onclick = e => {
          if (e.target.tagName === 'I' || !this.o.onSort) return;
          const i = +d.dataset.c;
          this.sort = this.sort?.c === i ? (this.sort.d > 0 ? { c: i, d: -1 } : null) : { c: i, d: 1 };
          this.commit(); this.header(); this.o.onSort(this.sort && { key: col.key, dir: this.sort.d });
        };
        d.querySelector('i').onmousedown = e => {
          const x = e.clientX, from = col.width;
          const move = m => { col.width = Math.max(40, from + m.clientX - x); this.header(); this.draw(); };
          const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up); };
          addEventListener('mousemove', move); addEventListener('mouseup', up); e.preventDefault();
        };
      });
    }

    range() {
      return { r1: Math.min(this.a.r, this.f.r), r2: Math.max(this.a.r, this.f.r), c1: Math.min(this.a.c, this.f.c), c2: Math.max(this.a.c, this.f.c) };
    }
    selectedRows() { const s = this.range(); return this.rows.slice(s.r1, s.r2 + 1); }

    draw() {
      const n = this.count(), s = this.range();
      this.inner.style.height = (n + 1) * H + 'px';
      const first = Math.max(0, Math.floor(this.el.scrollTop / H) - 5);
      const last = Math.min(n, first + Math.ceil(this.el.clientHeight / H) + 10);
      let html = '';
      for (let r = first; r < last; r++) {
        const row = this.rows[r];
        html += `<div class="iog-row ${row ? this.o.rowClass?.(row) || '' : ''}" data-r="${r}" style="top:${(r + 1) * H}px">`;
        this.o.columns.forEach((c, i) => {
          const v = row ? (c.cell ? c.cell(row) : { text: row[c.key] }) : { text: '' };
          const cls = [c.edit ? '' : 'ro', v.bad ? 'bad' : '', r >= s.r1 && r <= s.r2 && i >= s.c1 && i <= s.c2 ? 'in' : '', r === this.f.r && i === this.f.c ? 'at' : ''].join(' ');
          html += `<div data-c="${i}" class="${cls}" style="width:${c.width}px" title="${esc(v.title || v.text)}">${esc(v.text)}</div>`;
        });
        html += '</div>';
      }
      this.body.innerHTML = html;
    }

    hit(e) {
      const c = document.elementFromPoint(e.clientX, e.clientY)?.closest?.('.iog-row > div');
      return c && this.body.contains(c) ? { r: +c.parentElement.dataset.r, c: +c.dataset.c } : null;
    }

    select(p, extend) {
      this.f = { r: clamp(p.r, 0, Math.max(0, this.count() - 1)), c: clamp(p.c, 0, this.o.columns.length - 1) };
      if (!extend) this.a = { ...this.f };
      const top = this.f.r * H, view = this.el.clientHeight - 2 * H;
      if (top < this.el.scrollTop) this.el.scrollTop = top;
      else if (top > this.el.scrollTop + view) this.el.scrollTop = top - view;
      const left = this.o.columns.slice(0, this.f.c).reduce((x, c) => x + c.width, 0), w = this.o.columns[this.f.c].width;
      if (left < this.el.scrollLeft) this.el.scrollLeft = left;
      else if (left + w > this.el.scrollLeft + this.el.clientWidth) this.el.scrollLeft = left + w - this.el.clientWidth;
      this.draw(); this.o.onSelect?.();
    }

    key(e) {
      if (this.ed) return;
      const ctrl = e.ctrlKey || e.metaKey, page = Math.max(1, Math.floor(this.el.clientHeight / H) - 2);
      const go = (dr, dc) => { this.select({ r: this.f.r + dr, c: this.f.c + dc }, e.shiftKey); e.preventDefault(); };
      const last = this.count() - 1;
      switch (e.key) {
        case 'ArrowUp': return go(ctrl ? -last : -1, 0);
        case 'ArrowDown': return go(ctrl ? last : 1, 0);
        case 'ArrowLeft': return go(0, -1);
        case 'ArrowRight': return go(0, 1);
        case 'PageUp': return go(-page, 0);
        case 'PageDown': return go(page, 0);
        case 'Home': return go(ctrl ? -last : 0, -this.o.columns.length);
        case 'End': return go(ctrl ? last : 0, this.o.columns.length);
        case 'Tab': this.select({ r: this.f.r, c: this.f.c + (e.shiftKey ? -1 : 1) }); return e.preventDefault();
        case 'Enter': case 'F2': this.edit(); return e.preventDefault();
        case 'Delete': case 'Backspace': if (ctrl) this.o.onRemove?.(); else this.fill(() => ''); return e.preventDefault();
      }
      if (ctrl) {
        const k = e.key.toLowerCase();
        if (k === 'a') { this.a = { r: 0, c: 0 }; this.f = { r: Math.max(0, this.rows.length - 1), c: this.o.columns.length - 1 }; this.draw(); this.o.onSelect?.(); e.preventDefault(); }
        if (k === 'd') { const s = this.range(), top = this.rows[s.r1]; if (top) this.fill((r, key) => top[key], s.r1 + 1); e.preventDefault(); }
        if (k === 'z') { this.o.onUndo?.(); e.preventDefault(); }
        return;
      }
      if (e.key.length === 1 && !e.altKey) { this.edit(e.key); e.preventDefault(); }
    }

    // Set every editable cell of the selection.
    fill(value, from) {
      const s = this.range(), out = [];
      for (let r = from ?? s.r1; r <= s.r2 && r < this.rows.length; r++) {
        for (let c = s.c1; c <= s.c2; c++) { const col = this.o.columns[c]; if (col.edit) out.push({ index: r, key: col.key, value: value(r, col.key) }); }
      }
      if (out.length) this.o.onEdit(out);
    }

    copyText() {
      const s = this.range(), cols = this.o.columns.slice(s.c1, s.c2 + 1);
      return this.rows.slice(s.r1, s.r2 + 1).map(row => cols.map(c => String((c.cell ? c.cell(row).text : row[c.key]) ?? '').replace(/[\t\r\n]+/g, ' ')).join('\t')).join('\n');
    }

    paste(text) {
      const lines = text.replace(/\r/g, '').replace(/\n$/, '').split('\n').map(l => l.split('\t'));
      const s = this.range(), out = [];
      // One value on a selection fills it; a block starts at the top left cell.
      if (lines.length === 1 && lines[0].length === 1 && (s.r1 !== s.r2 || s.c1 !== s.c2)) return this.fill(() => lines[0][0].trim());
      lines.forEach((l, i) => {
        const r = s.r1 + i;
        if (r >= this.rows.length && !this.o.extraRow) return;
        l.forEach((v, j) => { const col = this.o.columns[s.c1 + j]; if (col?.edit) out.push({ index: r, key: col.key, value: v.trim() }); });
      });
      if (out.length) this.o.onEdit(out);
      this.a = { r: s.r1, c: s.c1 };
      this.select({ r: s.r1 + lines.length - 1, c: s.c1 + lines[0].length - 1 }, true);
    }

    edit(start) {
      const { r, c } = this.f, col = this.o.columns[c], row = this.rows[r];
      if (!col?.edit || (!row && !this.o.extraRow)) return;
      this.a = { ...this.f }; this.draw();
      const box = document.createElement('div');
      box.className = 'iog-ed';
      box.style.cssText = `top:${(r + 1) * H}px;left:${this.o.columns.slice(0, c).reduce((x, k) => x + k.width, 0)}px;width:${Math.max(col.width, 90)}px`;
      const cur = String(row?.[col.key] ?? '');
      const inp = document.createElement('input');
      inp.value = start ?? cur; inp.spellcheck = false; inp.autocomplete = 'off';
      if (col.options) {
        const id = 'iog-dl', dl = document.createElement('datalist'); dl.id = id;
        dl.innerHTML = col.options().map(v => `<option value="${esc(v)}">`).join('');
        box.appendChild(dl); inp.setAttribute('list', id);
      }
      box.prepend(inp); this.inner.appendChild(box);
      this.ed = { box, inp, r, key: col.key, cur };
      if (col.suggest) window.SkipperIo.suggest(inp, { search: q => col.suggest(q, row), pick: p => { inp.value = p.name; this.commit(); this.select({ r: r + 1, c }); this.el.focus({ preventScroll: true }); } });
      inp.focus({ preventScroll: true }); if (start === undefined) inp.select();
      inp.addEventListener('keydown', e => {
        if (e.defaultPrevented) return;
        const done = (dr, dc) => { this.commit(); this.el.focus({ preventScroll: true }); this.select({ r: r + dr, c: c + dc }); e.preventDefault(); e.stopPropagation(); };
        if (e.key === 'Enter') done(e.shiftKey ? -1 : 1, 0);
        else if (e.key === 'Tab') done(0, e.shiftKey ? -1 : 1);
        else if (e.key === 'Escape') { this.cancel(); this.el.focus({ preventScroll: true }); e.stopPropagation(); }
        else if (start !== undefined && !col.suggest && e.key === 'ArrowDown') done(1, 0);
        else if (start !== undefined && !col.suggest && e.key === 'ArrowUp') done(-1, 0);
      });
      inp.addEventListener('blur', () => this.commit());
    }

    cancel() { const e = this.ed; this.ed = null; e?.box.remove(); }
    commit() {
      const e = this.ed; if (!e) return;
      this.ed = null; const v = e.inp.value.trim(); e.box.remove();
      if (v !== e.cur) this.o.onEdit([{ index: e.r, key: e.key, value: v }]);
    }
  }
  window.IoGrid = IoGrid;
})();
