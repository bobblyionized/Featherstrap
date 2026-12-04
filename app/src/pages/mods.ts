import * as api from '../api';
import type { AppState, CursorPreset, ModsInfo } from '../api';
import { fill, h, icon, setText, uid } from '../dom';
import * as icons from '../icons';
import * as store from '../store';
import { button, group, pageHead, switchRow, whileBusy } from '../ui';
import type { Page, Part } from '../ui';
import { openFontsDialog } from './fonts-dialog';

function strengthWord(strength: number): string {
  if (strength <= 0.35) return 'Light';
  if (strength <= 0.65) return 'Medium';
  return 'Heavy';
}

function formatFileSize(kb: number): string {
  if (kb >= 1024) return `${(kb / 1024).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(kb))} KB`;
}

function strengthRow(): Part {
  const id = uid('strength');
  const descId = uid('desc');
  const slider = h('input', {
    id,
    type: 'range',
    class: 'range',
    min: '0.1',
    max: '0.9',
    step: '0.05',
    'aria-describedby': descId,
  });
  const readout = h('output', { class: 'readout', for: id });

  function show(strength: number): void {
    const percent = Math.round(strength * 100);
    const word = strengthWord(strength);
    setText(readout, `${word}, ${percent}%`);
    slider.setAttribute('aria-valuetext', `${word}, ${percent} percent`);
    // Lets the track show how far along the thumb is.
    slider.style.setProperty('--fill', `${((strength - 0.1) / 0.8) * 100}%`);
  }

  slider.addEventListener('input', () => {
    const strength = Math.min(0.9, Math.max(0.1, Math.round(Number(slider.value) * 100) / 100));
    show(strength);
    store.updateConfig((config) => void (config.motionBlur.strength = strength));
  });

  const el = h(
    'div',
    { class: 'row' },
    h(
      'div',
      null,
      h('label', { for: id }, 'Strength'),
      h('p', { id: descId }, 'Light keeps most of each new frame. Heavy leaves longer trails behind anything that moves.'),
    ),
    h('div', { class: 'slider' }, slider, readout),
  );

  return {
    el,
    sync(state) {
      const strength = state.config.motionBlur.strength;
      if (document.activeElement !== slider) slider.value = String(strength);
      show(strength);
    },
  };
}

export function createMods(): Page {
  let mods: ModsInfo | null = null;
  let loading = false;

  // ---------- motion blur ----------

  const blur = group('Motion blur', 'Drawn over the Roblox window', [
    switchRow({
      name: 'Motion blur',
      desc:
        'Blends each frame with the ones before it, the way Minecraft clients do. It is drawn over the Roblox window from outside, and nothing is added to the game. ' +
        'It costs a little graphics time and adds about one frame of delay. It works in windowed and borderless fullscreen.',
      get: (state) => state.config.motionBlur.enabled,
      set: (on) => store.updateConfig((config) => void (config.motionBlur.enabled = on)),
    }),
    strengthRow(),
  ]);

  // ---------- sound and font ----------

  interface Slot {
    el: HTMLElement;
    update(info: ModsInfo | null): void;
  }

  function slot(options: {
    name: string;
    describe: (info: ModsInfo) => { set: boolean; text: string };
    choose: () => Promise<ModsInfo | null>;
    remove: (info: ModsInfo) => Promise<ModsInfo>;
    /** More buttons, placed before "Choose file". */
    extra?: HTMLButtonElement[];
  }): Slot {
    const desc = h('p', null, 'Checking the mods folder.');
    const choose = button('Choose file', () => {
      void whileBusy(choose, async () => {
        try {
          const next = await options.choose();
          if (next) setMods(next);
        } catch (error) {
          store.reportError(error);
        }
      });
    });
    const remove = button('Remove', () => {
      void whileBusy(remove, async () => {
        if (!mods) return;
        try {
          setMods(await options.remove(mods));
          choose.focus();
        } catch (error) {
          store.reportError(error);
        }
      });
    });
    remove.setAttribute('aria-label', `Remove ${options.name.toLowerCase()}`);
    choose.setAttribute('aria-label', `Choose file for ${options.name.toLowerCase()}`);
    remove.hidden = true;
    choose.disabled = true;
    const extra = options.extra ?? [];
    for (const control of extra) control.disabled = true;
    const el = h(
      'div',
      { class: 'row' },
      h('div', null, h('div', { class: 'name' }, options.name), desc),
      h('div', { class: 'row-actions' }, ...extra, choose, remove),
    );
    return {
      el,
      update(info) {
        if (!info) return;
        const { set, text } = options.describe(info);
        setText(desc, text);
        choose.disabled = false;
        for (const control of extra) control.disabled = false;
        remove.hidden = !set;
      },
    };
  }

  const has = (info: ModsInfo, path: string) =>
    info.files.some((file) => file.path.toLowerCase() === path.toLowerCase());

  const deathSound = slot({
    name: 'Death sound',
    describe: (info) =>
      has(info, api.DEATH_SOUND_PATH)
        ? { set: true, text: "Your sound plays in place of Roblox's." }
        : { set: false, text: "Roblox's own sound. Choose an .ogg file to replace it." },
    choose: async () => {
      const source = await api.pickFile('Ogg sound', ['ogg']);
      return source ? api.modsImport(source, api.DEATH_SOUND_PATH) : null;
    },
    remove: () => api.modsRemove(api.DEATH_SOUND_PATH),
  });

  const browseFonts = button('Browse fonts', () => {
    openFontsDialog(mods?.font ?? null, setMods);
  });

  const font = slot({
    name: 'Font',
    describe: (info) =>
      info.font !== null
        ? { set: true, text: `${info.font} is used for text in Roblox.` }
        : {
            set: false,
            text: "Roblox's own fonts. Browse the font library, or choose a .ttf or .otf file of your own.",
          },
    choose: async () => {
      const source = await api.pickFile('Font', ['ttf', 'otf']);
      return source ? api.modsSetFont(source) : null;
    },
    remove: () => api.modsSetFont(null),
    extra: [browseFonts],
  });

  const slots = [deathSound, font];
  const slotPaths = new Set([api.DEATH_SOUND_PATH, ...api.CURSOR_PATHS].map((path) => path.toLowerCase()));

  const sounds = h(
    'section',
    { class: 'group' },
    h('header', null, h('h2', null, 'Sound and font')),
    h('div', { class: 'rows' }, ...slots.map((s) => s.el)),
  );

  // ---------- cursor ----------

  /** The preset in use, "custom" for a picked file, or null for Roblox's own. */
  function cursorInUse(info: ModsInfo): string | null {
    // An older backend does not say; the files in the folder still do.
    if (info.cursor === undefined) return api.CURSOR_PATHS.some((path) => has(info, path)) ? 'custom' : null;
    return info.cursor;
  }

  interface CursorTile {
    id: string | null; // null is Roblox's own cursor
    el: HTMLButtonElement;
    mark: HTMLElement;
  }
  let cursorTiles: CursorTile[] = [];
  let cursorsRequested = false;
  let cursorBusy = false;

  const cursorGrid = h('div', { class: 'cursors', role: 'radiogroup', 'aria-label': 'Cursor' });
  const cursorNote = h('p', { class: 'sub', role: 'status' });

  async function useCursor(id: string | null): Promise<void> {
    if (cursorBusy) return;
    cursorBusy = true;
    try {
      setMods(await api.cursorsUse(id));
    } catch (error) {
      store.reportError(error);
    } finally {
      cursorBusy = false;
    }
  }

  function cursorTile(id: string | null, name: string, description: string, preview: Node): CursorTile {
    const mark = h('span', { class: 'cursor-mark', hidden: true }, 'In use');
    const el = h(
      'button',
      { type: 'button', class: 'cursor-tile', role: 'radio', 'aria-checked': 'false' },
      h('span', { class: 'cursor-preview' }, preview),
      h('span', { class: 'cursor-text' }, h('strong', null, name), h('span', null, description), mark),
    );
    el.addEventListener('click', () => void useCursor(id));
    return { id, el, mark };
  }

  function paintCursors(info: ModsInfo | null): void {
    if (!info) return;
    const inUse = cursorInUse(info);
    const known = cursorTiles.some((tile) => tile.id === inUse);
    // Exactly one tile is reachable with Tab: the focused one, else the one in
    // use, else the first. The arrow keys move between them.
    const focused = cursorTiles.find((tile) => tile.el === document.activeElement);
    const chosen = cursorTiles.find((tile) => tile.id === inUse);
    const stop = focused ?? chosen ?? cursorTiles[0];
    for (const tile of cursorTiles) {
      const on = tile.id === inUse;
      tile.el.setAttribute('aria-checked', String(on));
      tile.mark.hidden = !on;
      tile.el.tabIndex = tile === stop ? 0 : -1;
    }
    setText(
      cursorNote,
      inUse !== null && !known && cursorTiles.length > 0
        ? 'Your own image is in use. Pick a cursor above to replace it.'
        : '',
    );
  }

  // Arrow keys move between the tiles. Enter or Space picks the focused one.
  cursorGrid.addEventListener('keydown', (event) => {
    const index = cursorTiles.findIndex((tile) => tile.el === document.activeElement);
    if (index < 0) return;
    const count = cursorTiles.length;
    let next = index;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = (index + 1) % count;
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') next = (index + count - 1) % count;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = count - 1;
    else return;
    event.preventDefault();
    for (const tile of cursorTiles) tile.el.tabIndex = -1;
    const target = cursorTiles[next];
    if (target) {
      target.el.tabIndex = 0;
      target.el.focus();
    }
  });

  function showCursors(presets: CursorPreset[]): void {
    cursorTiles = [
      cursorTile(null, "Roblox's own cursor", 'The arrow Roblox comes with.', icon(icons.cursorArrow)),
      ...presets.map((preset) =>
        cursorTile(
          preset.id,
          preset.name,
          preset.description,
          h('img', { alt: '', width: 40, height: 40, decoding: 'async', draggable: 'false', src: preset.preview }),
        ),
      ),
    ];
    fill(cursorGrid, ...cursorTiles.map((tile) => tile.el));
    paintCursors(mods);
  }

  function loadCursors(): void {
    if (cursorsRequested) return;
    cursorsRequested = true;
    fill(cursorGrid, h('p', { class: 'sub' }, 'Loading the cursors.'));
    api.cursorsList().then(showCursors, (error: unknown) => {
      cursorsRequested = false;
      const retry = button('Try again', loadCursors);
      fill(
        cursorGrid,
        h('p', { class: 'sub' }, `Couldn't load the cursors. ${api.errorText(error)}`),
        retry,
      );
    });
  }

  const ownCursor = button('Choose my own file', () => {
    void whileBusy(ownCursor, async () => {
      try {
        const source = await api.pickFile('PNG image', ['png']);
        if (!source) return;
        // Roblox keeps two copies of the arrow, for near and far targets.
        let next: ModsInfo | null = null;
        for (const path of api.CURSOR_PATHS) next = await api.modsImport(source, path);
        if (next) setMods(next);
      } catch (error) {
        store.reportError(error);
      }
    });
  });

  const cursors = h(
    'section',
    { class: 'group' },
    h('header', null, h('h2', null, 'Cursor'), h('span', { class: 'sub' }, "Used in place of Roblox's arrow")),
    h(
      'div',
      { class: 'rows cursor-panel' },
      cursorGrid,
      h('div', { class: 'cursor-foot' }, cursorNote, ownCursor),
    ),
  );

  // ---------- other files ----------

  const fileRows = h('div', { class: 'filelist' });
  const openFolder = button('Open mods folder', () => {
    api.openFolder('mods').catch(store.reportError);
  });
  const others = h(
    'section',
    { class: 'group' },
    h('header', null, h('h2', null, 'Other files')),
    h(
      'div',
      { class: 'rows' },
      fileRows,
      h(
        'div',
        { class: 'row' },
        h(
          'p',
          null,
          "The mods folder mirrors Roblox's own folders: a file at content\\sounds\\ouch.ogg in it stands in for Roblox's file at the same path.",
        ),
        openFolder,
      ),
    ),
  );

  let filesSignature: string | null = null;

  function renderFiles(info: ModsInfo): void {
    const files = info.files.filter((file) => !slotPaths.has(file.path.toLowerCase()));
    // Leave the rows alone when nothing changed, so keyboard focus stays put.
    const signature = JSON.stringify(files);
    if (signature === filesSignature) return;
    filesSignature = signature;
    if (files.length === 0) {
      fill(
        fileRows,
        h(
          'p',
          { class: 'empty' },
          'No other files yet. Open the mods folder and drop files in, using the same folder names Roblox uses.',
        ),
      );
      return;
    }
    fill(
      fileRows,
      ...files.map((file) => {
        const remove = button('Remove', () => {
          void whileBusy(remove, async () => {
            const buttons = [...fileRows.querySelectorAll('button')];
            const index = buttons.indexOf(remove);
            try {
              setMods(await api.modsRemove(file.path));
              const after = [...fileRows.querySelectorAll('button')];
              (after[Math.min(index, after.length - 1)] ?? openFolder).focus();
            } catch (error) {
              store.reportError(error);
            }
          });
        });
        remove.setAttribute('aria-label', `Remove ${file.path}`);
        return h(
          'div',
          { class: 'row file' },
          h('span', { class: 'filepath' }, file.path),
          h('span', { class: 'filesize' }, formatFileSize(file.sizeKb)),
          remove,
        );
      }),
    );
  }

  function setMods(info: ModsInfo): void {
    mods = info;
    for (const s of slots) s.update(info);
    paintCursors(info);
    renderFiles(info);
  }

  async function refresh(): Promise<void> {
    if (loading) return;
    loading = true;
    try {
      setMods(await api.modsList());
    } catch (error) {
      store.reportError(error);
    } finally {
      loading = false;
    }
  }

  const el = h(
    'section',
    { class: 'page', id: 'mods' },
    pageHead('Mods', 'Motion blur, and your own sound, font and cursor.'),
    blur.el,
    sounds,
    cursors,
    others,
  );

  // Files may have been dropped into the folder while the window was in the
  // background, so look again when it comes back.
  window.addEventListener('focus', () => {
    if (!el.hidden) void refresh();
  });

  return {
    el,
    sync(state: AppState) {
      blur.sync(state);
    },
    shown() {
      void refresh();
      loadCursors();
    },
  };
}
