// The font browser: the Fontsource library from fonts_list, searchable, with
// each family shown in its own typeface. The list has about 1,900 entries, so
// only the rows on screen (plus a few either side) exist at any time, and a
// preview font is fetched only for rows that have stayed on screen for a moment.

import * as api from '../api';
import type { FontEntry, ModsInfo } from '../api';
import { fill, h, setText, uid } from '../dom';
import { button } from '../ui';

const ROW_HEIGHT = 72; // must match .fontrow in styles.css
const BUFFER = 3; // rows kept ready above and below the visible ones
const SAMPLE = 'The quick brown fox, 0123456789';
const PREVIEW_PAUSE = 160; // ms a row has to stay on screen before its font is fetched
const PREVIEW_LIMIT = 60; // preview fonts kept in memory at once

const categories = [
  { value: '', label: 'All' },
  { value: 'sans-serif', label: 'Sans-serif' },
  { value: 'serif', label: 'Serif' },
  { value: 'display', label: 'Display' },
  { value: 'handwriting', label: 'Handwriting' },
  { value: 'monospace', label: 'Monospace' },
];

function categoryLabel(category: string): string {
  return categories.find((entry) => entry.value === category)?.label ?? '';
}

// ---------- preview fonts ----------

// Kept between openings of the dialog, oldest first.
const previewFaces = new Map<string, FontFace>();
const previewLoads = new Map<string, Promise<boolean>>();

const previewFamily = (id: string) => `fs-preview-${id}`;

/** Fetches one preview font. Resolves to false when it cannot be loaded; the row then keeps the UI font. */
function loadPreview(id: string): Promise<boolean> {
  const known = previewLoads.get(id);
  if (known) return known;
  const load = (async () => {
    try {
      const face = new FontFace(previewFamily(id), `url("${api.fontPreviewUrl(id)}")`);
      await face.load();
      document.fonts.add(face);
      previewFaces.set(id, face);
      return true;
    } catch {
      return false;
    }
  })();
  previewLoads.set(id, load);
  return load;
}

/** Lets go of the oldest preview fonts that are not on screen. */
function trimPreviews(onScreen: (id: string) => boolean): void {
  for (const [id, face] of previewFaces) {
    if (previewFaces.size <= PREVIEW_LIMIT) break;
    if (onScreen(id)) continue;
    document.fonts.delete(face);
    previewFaces.delete(id);
    previewLoads.delete(id);
  }
}

// ---------- dialog ----------

/**
 * `current` is the family in use now, if any. `onUsed` gets the new ModsInfo
 * once a font has been downloaded and set.
 */
export function openFontsDialog(current: string | null, onUsed: (info: ModsInfo) => void): void {
  const titleId = uid('fonts-title');
  const descId = uid('fonts-desc');

  let all: FontEntry[] = [];
  let shown: FontEntry[] = [];
  let busyId: string | null = null; // the font being downloaded
  let closed = false;
  const inUse = (current ?? '').trim().toLowerCase();

  // ---------- controls ----------

  const search = h('input', {
    type: 'search',
    class: 'input fontsearch',
    placeholder: 'Search fonts',
    'aria-label': 'Search fonts',
    spellcheck: 'false',
    autocomplete: 'off',
    autofocus: true,
  });
  const category = h(
    'select',
    { 'aria-label': 'Category' },
    ...categories.map((entry) => h('option', { value: entry.value }, entry.label)),
  );
  const count = h('p', { class: 'sub', role: 'status' });
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });

  function showProblem(text: string | null): void {
    problem.hidden = text === null;
    problem.textContent = text ?? '';
  }

  // ---------- the list ----------

  const inner = h('div', { class: 'fontlist-inner', role: 'list' });
  const message = h('p', { class: 'sub pad' }, 'Loading the font list.');
  const viewport = h('div', { class: 'fontlist' }, message, inner);

  interface Row {
    el: HTMLElement;
    face: HTMLElement;
    use: HTMLButtonElement;
    entry: FontEntry;
  }
  const rows = new Map<number, Row>(); // by position in `shown`

  function paintUse(row: Row): void {
    const mine = row.entry.family.toLowerCase() === inUse;
    const downloading = busyId === row.entry.id;
    setText(row.use, downloading ? 'Downloading' : mine ? 'In use' : 'Use this font');
    if (busyId !== null || mine) row.use.setAttribute('aria-disabled', 'true');
    else row.use.removeAttribute('aria-disabled');
  }

  function showPreview(row: Row): void {
    row.face.style.fontFamily = `"${previewFamily(row.entry.id)}", var(--body)`;
  }

  function buildRow(entry: FontEntry, index: number): Row {
    const use = h('button', { type: 'button', class: 'ghost small', 'aria-label': `Use ${entry.family}` });
    const kind = categoryLabel(entry.category);
    // Both lines are plain text nodes; the family name is never parsed as HTML.
    const face = h(
      'div',
      { class: 'fontface' },
      h('div', { class: 'fontname' }, entry.family),
      h('div', { class: 'fontsample' }, SAMPLE),
    );
    const el = h(
      'div',
      { class: 'fontrow', role: 'listitem', 'data-index': index },
      face,
      kind ? h('span', { class: 'fontkind' }, kind) : null,
      use,
    );
    el.style.top = `${index * ROW_HEIGHT}px`;
    const row: Row = { el, face, use, entry };
    use.addEventListener('click', () => void useFont(row));
    paintUse(row);
    if (previewFaces.has(entry.id)) showPreview(row);
    return row;
  }

  function clearRows(): void {
    for (const row of rows.values()) row.el.remove();
    rows.clear();
  }

  /** Makes the rows that are on screen (plus the buffer) exist, and no others. */
  function render(): void {
    const total = shown.length;
    inner.style.height = `${total * ROW_HEIGHT}px`;
    const top = viewport.scrollTop;
    const first = Math.max(0, Math.floor(top / ROW_HEIGHT) - BUFFER);
    const last = Math.min(total - 1, Math.ceil((top + viewport.clientHeight) / ROW_HEIGHT) + BUFFER);

    for (const [index, row] of rows) {
      if (index >= first && index <= last) continue;
      row.el.remove();
      rows.delete(index);
    }
    for (let index = first; index <= last; index++) {
      if (rows.has(index)) continue;
      const entry = shown[index];
      if (!entry) continue;
      const row = buildRow(entry, index);
      // Keep the rows in reading order, so Tab moves down the list. Rows that
      // already exist are never moved: moving one would drop keyboard focus.
      let before: Node | null = null;
      for (let later = index + 1; later <= last; later++) {
        const existing = rows.get(later);
        if (existing) {
          before = existing.el;
          break;
        }
      }
      inner.insertBefore(row.el, before);
      rows.set(index, row);
    }
    queuePreviews();
  }

  let previewTimer: number | undefined;

  /** Fetches fonts for the rows on screen, once scrolling has paused. */
  function queuePreviews(): void {
    // In a plain browser (mock mode) nothing is fetched; rows keep the UI font.
    if (!api.isTauri) return;
    window.clearTimeout(previewTimer);
    previewTimer = window.setTimeout(() => {
      if (closed) return;
      const top = viewport.scrollTop;
      const bottom = top + viewport.clientHeight;
      for (const [index, row] of rows) {
        const y = index * ROW_HEIGHT;
        if (y + ROW_HEIGHT < top || y > bottom) continue; // in the buffer, not on screen
        if (previewFaces.has(row.entry.id)) continue;
        const id = row.entry.id;
        void loadPreview(id).then((ok) => {
          if (!ok || closed) return;
          for (const live of rows.values()) if (live.entry.id === id) showPreview(live);
          trimPreviews((other) => [...rows.values()].some((live) => live.entry.id === other));
        });
      }
    }, PREVIEW_PAUSE);
  }

  let scrollQueued = false;
  viewport.addEventListener(
    'scroll',
    () => {
      if (scrollQueued) return;
      scrollQueued = true;
      requestAnimationFrame(() => {
        scrollQueued = false;
        if (!closed) render();
      });
    },
    { passive: true },
  );

  // Up and Down move between the "Use this font" buttons, scrolling as needed.
  viewport.addEventListener('keydown', (event) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    const rowEl = (event.target as HTMLElement).closest<HTMLElement>('.fontrow');
    if (!rowEl) return;
    const index = Number(rowEl.dataset['index']) + (event.key === 'ArrowDown' ? 1 : -1);
    if (!(index >= 0 && index < shown.length)) return;
    event.preventDefault();
    const y = index * ROW_HEIGHT;
    if (y < viewport.scrollTop) viewport.scrollTop = y;
    else if (y + ROW_HEIGHT > viewport.scrollTop + viewport.clientHeight) {
      viewport.scrollTop = y + ROW_HEIGHT - viewport.clientHeight;
    }
    render();
    rows.get(index)?.use.focus({ preventScroll: true });
  });

  function applyFilter(): void {
    const words = search.value.trim().toLowerCase();
    const kind = category.value;
    shown = all.filter(
      (entry) => (kind === '' || entry.category === kind) && (words === '' || entry.family.toLowerCase().includes(words)),
    );
    clearRows();
    viewport.scrollTop = 0;
    if (all.length === 0) return;
    message.hidden = shown.length > 0;
    if (shown.length === 0) setText(message, 'No font matches. Try fewer letters, or another category.');
    const total = shown.length.toLocaleString('en-US');
    if (shown.length === all.length) setText(count, `${total} fonts`);
    else setText(count, shown.length === 1 ? '1 font matches' : `${total} fonts match`);
    render();
  }

  search.addEventListener('input', applyFilter);
  category.addEventListener('change', applyFilter);

  // ---------- using a font ----------

  async function useFont(row: Row): Promise<void> {
    if (row.use.getAttribute('aria-disabled') === 'true') return;
    const entry = row.entry;
    busyId = entry.id;
    showProblem(null);
    for (const live of rows.values()) paintUse(live);
    setText(count, `Downloading ${entry.family}.`);
    try {
      const info = await api.fontsUse(entry.id);
      onUsed(info); // the font is set even if the dialog was closed meanwhile
      if (!closed) dialog.close();
    } catch (error) {
      busyId = null;
      if (closed) return;
      for (const live of rows.values()) paintUse(live);
      setText(count, '');
      showProblem(`Couldn't set ${entry.family}. ${api.errorText(error)}`);
    }
  }

  // ---------- frame ----------

  async function loadList(): Promise<void> {
    message.hidden = false;
    setText(message, 'Loading the font list.');
    try {
      all = await api.fontsList();
      if (closed) return;
      if (all.length === 0) {
        setText(message, 'The font list is empty.');
        return;
      }
      applyFilter();
    } catch (error) {
      if (closed) return;
      const retry = button('Try again', () => {
        search.focus();
        void loadList();
      });
      fill(message, `Couldn't load the font list. ${api.errorText(error)} `, retry);
    }
  }

  const dialog = h(
    'dialog',
    { class: 'dialog fonts', 'aria-labelledby': titleId, 'aria-describedby': descId },
    // The padding lives on the inner box, so a click on the <dialog> itself is the backdrop.
    h(
      'div',
      { class: 'dialog-body' },
      h('h2', { id: titleId }, 'Browse fonts'),
      h(
        'p',
        { class: 'sub', id: descId },
        'Open-source fonts from Fontsource. Pick one and Featherstrap downloads it and uses it for text in Roblox.',
      ),
      h('div', { class: 'fontbar' }, search, category),
      viewport,
      problem,
      h('div', { class: 'dialog-foot' }, count, button('Close', () => dialog.close())),
    ),
  );

  // The list is as tall as the window allows, so a resize changes what is on screen.
  const sizeWatch = new ResizeObserver(() => {
    if (!closed && shown.length > 0) render();
  });
  sizeWatch.observe(viewport);

  dialog.addEventListener('close', () => {
    closed = true;
    window.clearTimeout(previewTimer);
    sizeWatch.disconnect();
    dialog.remove();
  });
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog) dialog.close();
  });

  document.body.appendChild(dialog);
  dialog.showModal();
  void loadList();
}
