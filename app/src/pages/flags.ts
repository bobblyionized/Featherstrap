// The flag editor: every flag Featherstrap will write, in one searchable table.
// Your own flags can be added, edited in place, imported from JSON and exported.

import * as api from '../api';
import type { AppState, FlagImport, FlagInfo } from '../api';
import { fill, h, setText, uid } from '../dom';
import * as store from '../store';
import { button, pageHead, switchControl, whileBusy } from '../ui';
import type { Page } from '../ui';

const NAME_RULE = /^[A-Za-z0-9_]+$/;

type Status = 'preset' | 'used' | 'denied' | 'unchecked-listed' | 'unchecked-unlisted';

const statusText: Record<Status, string> = {
  preset: 'From your Performance settings',
  used: 'Used by Roblox at your last launch',
  denied: 'Denied by Roblox at your last launch',
  'unchecked-listed': 'On the allowlist; not launched yet',
  'unchecked-unlisted': 'Not on the allowlist; Roblox will most likely deny it',
};

interface Row {
  name: string;
  value: string;
  status: Status;
  mine: boolean;
}

function plural(n: number, one: string, many: string): string {
  return n === 1 ? `1 ${one}` : `${n} ${many}`;
}

// ---------- dialogs ----------

function openDialog(title: string, build: (close: () => void) => HTMLElement[]): HTMLDialogElement {
  const titleId = uid('dialog-title');
  const dialog = h('dialog', { class: 'dialog', 'aria-labelledby': titleId });
  const close = () => dialog.close();
  // The padding lives on the inner box, so a click on the <dialog> itself is the backdrop.
  dialog.appendChild(h('div', { class: 'dialog-body' }, h('h2', { id: titleId }, title), ...build(close)));
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog) close();
  });
  dialog.addEventListener('close', () => dialog.remove());
  document.body.appendChild(dialog);
  dialog.showModal();
  return dialog;
}

function openImport(current: Record<string, string>): void {
  const textId = uid('import-text');
  const area = h('textarea', {
    id: textId,
    class: 'input flagjson',
    spellcheck: 'false',
    rows: '9',
    placeholder: '{\n  "FFlagExample": "True",\n  "DFIntExample": "100"\n}',
  });
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });
  const summary = h('p', { class: 'sub', role: 'status' });
  let replaceAll = false;
  const replaceLabelId = uid('replace');
  const replaceSwitch = switchControl(replaceLabelId, null, (on) => {
    replaceAll = on;
    replaceSwitch.set(on);
  });
  replaceSwitch.set(false);

  const fail = (text: string | null) => {
    problem.hidden = text === null;
    problem.textContent = text ?? '';
  };

  function apply(list: FlagImport, close: () => void): void {
    const names = Object.keys(list.flags);
    if (names.length === 0) {
      fail(list.skipped.length > 0 ? `Nothing could be imported. ${list.skipped[0]}.` : 'That list has no flags in it.');
      return;
    }
    const replaced = replaceAll ? 0 : names.filter((name) => name in current).length;
    store.updateConfig((config) => {
      if (replaceAll) config.customFlags = {};
      Object.assign(config.customFlags, list.flags);
    });
    close();
    const parts = [`Imported ${plural(names.length, 'flag', 'flags')}`];
    if (replaced > 0) parts.push(`${replaced} replaced a value you already had`);
    if (list.skipped.length > 0) parts.push(`${list.skipped.length} left out (${list.skipped.slice(0, 2).join('; ')})`);
    announce(`${parts.join(', ')}.`);
  }

  openDialog('Import flags', (close) => {
    const importButton = button('Import', () => void run(), 'primary');
    const fileButton = button('Choose a file', () => void pick());

    async function run(): Promise<void> {
      fail(null);
      await whileBusy(importButton, async () => {
        try {
          apply(await api.flagsParse(area.value), close);
        } catch (error) {
          fail(api.errorText(error));
          area.focus();
        }
      });
    }

    async function pick(): Promise<void> {
      fail(null);
      const path = await api.pickFile('Flag list', ['json', 'txt']);
      if (!path) return;
      await whileBusy(fileButton, async () => {
        try {
          const list = await api.flagsReadFile(path);
          // Show what the file holds, so it can be checked or trimmed before importing.
          area.value = JSON.stringify(list.flags, null, 2);
          const left = list.skipped.length > 0 ? ` ${list.skipped.length} entries were left out.` : '';
          setText(summary, `Read ${plural(Object.keys(list.flags).length, 'flag', 'flags')} from the file.${left}`);
        } catch (error) {
          fail(api.errorText(error));
        }
      });
    }

    return [
      h(
        'p',
        { class: 'sub' },
        'Paste a flag list as JSON, or choose a .json file. This is the same format other Roblox launchers export.',
      ),
      h('label', { for: textId, class: 'field-label' }, 'Flag list'),
      area,
      h(
        'div',
        { class: 'inline-switch' },
        replaceSwitch.el,
        h('span', { id: replaceLabelId }, 'Remove the flags I have now first'),
      ),
      summary,
      problem,
      h('div', { class: 'dialog-foot' }, fileButton, h('span', { class: 'spacer' }), button('Cancel', close), importButton),
    ];
  });
  area.focus();
}

function openDeleteAll(count: number): void {
  openDialog('Delete all your flags?', (close) => [
    h(
      'p',
      { class: 'sub' },
      `This removes ${plural(count, 'flag', 'flags')} you added. Flags that come from your Performance settings stay. Export first if you want a copy.`,
    ),
    h(
      'div',
      { class: 'dialog-foot' },
      h('span', { class: 'spacer' }),
      button('Keep them', close),
      button(
        'Delete all',
        () => {
          store.updateConfig((config) => void (config.customFlags = {}));
          close();
          announce(`Deleted ${plural(count, 'flag', 'flags')}.`);
        },
        'primary',
      ),
    ),
  ]);
}

// ---------- page ----------

let announce: (text: string) => void = () => undefined;

export function createFlags(): Page {
  let allowlist: FlagInfo[] = [];
  let custom: Record<string, string> = {};
  let rows: Row[] = [];
  let query = '';

  // ---------- master switch ----------

  const enabledLabelId = uid('flags-enabled');
  const enabledSwitch = switchControl(enabledLabelId, null, (on) => {
    store.updateConfig((config) => void (config.flagsEnabled = on));
  });
  const enabledNote = h('p', null);
  const master = h(
    'div',
    { class: 'rows' },
    h(
      'div',
      { class: 'row' },
      h('div', null, h('div', { class: 'name', id: enabledLabelId }, 'Write flags when Roblox starts'), enabledNote),
      enabledSwitch.el,
    ),
  );

  // ---------- toolbar ----------

  const searchId = uid('flag-search');
  const search = h('input', {
    id: searchId,
    type: 'search',
    class: 'input flagsearch',
    spellcheck: 'false',
    autocomplete: 'off',
    placeholder: 'Search flags',
    'aria-label': 'Search flags',
  });
  search.addEventListener('input', () => {
    query = search.value.trim().toLowerCase();
    renderRows();
  });

  const status = h('p', { class: 'sub flagstatus', role: 'status' });
  announce = (text) => setText(status, text);

  const importButton = button('Import JSON', () => openImport(custom));
  const exportButton = button('Export JSON', () => void exportFile());
  const copyButton = button('Copy JSON', () => void copyJson());
  const deleteButton = button('Delete all', () => openDeleteAll(Object.keys(custom).length));

  async function exportFile(): Promise<void> {
    await store.flush();
    const path = await api.pickSaveFile('Flag list', 'featherstrap-flags.json', 'json');
    if (!path) return;
    await whileBusy(exportButton, async () => {
      try {
        await api.flagsExportFile(path, false);
        announce(`Saved ${plural(Object.keys(custom).length, 'flag', 'flags')} to ${path}.`);
      } catch (error) {
        announce(api.errorText(error));
      }
    });
  }

  async function copyJson(): Promise<void> {
    await store.flush();
    try {
      await navigator.clipboard.writeText(await api.flagsExportText(false));
      announce(`Copied ${plural(Object.keys(custom).length, 'flag', 'flags')} as JSON.`);
    } catch (error) {
      announce(`Couldn't copy: ${api.errorText(error)}`);
    }
  }

  const toolbar = h(
    'div',
    { class: 'flagbar' },
    search,
    h('span', { class: 'spacer' }),
    importButton,
    exportButton,
    copyButton,
    deleteButton,
  );

  // ---------- add ----------

  const nameId = uid('flag-name');
  const valueId = uid('flag-value');
  const listId = uid('flag-names');
  const nameInput = h('input', {
    id: nameId,
    type: 'text',
    class: 'input',
    spellcheck: 'false',
    autocomplete: 'off',
    placeholder: 'FFlagExample',
    list: listId,
  });
  const valueInput = h('input', {
    id: valueId,
    type: 'text',
    class: 'input',
    spellcheck: 'false',
    autocomplete: 'off',
    placeholder: 'True, False or a number',
  });
  const nameOptions = h('datalist', { id: listId });
  const hint = h('p', { class: 'sub' });
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });

  function showProblem(text: string | null): void {
    problem.hidden = text === null;
    problem.textContent = text ?? '';
  }

  function updateHint(): void {
    const name = nameInput.value.trim();
    const known = allowlist.find((flag) => flag.name === name);
    if (known) {
      const kind = known.kind === 'bool' ? 'Takes True or False.' : 'Takes a whole number.';
      setText(hint, `${known.description} ${kind}`);
    } else if (name !== '' && NAME_RULE.test(name)) {
      setText(hint, 'Not on the allowlist. It is written as you type it; Roblox will most likely deny it, and this page will say so after your next launch.');
    } else {
      setText(hint, 'Any flag name is accepted. Names on the allowlist are suggested as you type.');
    }
  }
  nameInput.addEventListener('input', () => {
    showProblem(null);
    updateHint();
  });

  const form = h(
    'form',
    { class: 'rows addflag', novalidate: true },
    h(
      'div',
      { class: 'addflag-fields' },
      h('div', { class: 'field grow' }, h('label', { for: nameId }, 'Flag name'), nameInput, nameOptions),
      h('div', { class: 'field' }, h('label', { for: valueId }, 'Value'), valueInput),
      h('button', { type: 'submit', class: 'primary' }, 'Add flag'),
    ),
    hint,
    problem,
  );

  /** Checks a value against what an allowlisted flag takes. Returns the stored form, or an error. */
  function normalise(name: string, raw: string): { value: string } | { error: string } {
    const value = raw.trim();
    const known = allowlist.find((flag) => flag.name === name);
    if (known?.kind === 'bool') {
      const lower = value.toLowerCase();
      if (lower !== 'true' && lower !== 'false') return { error: `${name} is an on/off flag. Type True or False.` };
      return { value: lower === 'true' ? 'True' : 'False' };
    }
    if (known?.kind === 'int') {
      if (!/^-?\d+$/.test(value)) return { error: `${name} takes a whole number.` };
      return { value: String(Number(value)) };
    }
    if (value === '') return { error: 'Type a value first.' };
    if (value.toLowerCase() === 'true') return { value: 'True' };
    if (value.toLowerCase() === 'false') return { value: 'False' };
    return { value };
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    showProblem(null);
    const name = nameInput.value.trim();
    if (name === '') {
      showProblem('Type a flag name first.');
      nameInput.focus();
      return;
    }
    if (!NAME_RULE.test(name)) {
      showProblem('Flag names use only letters, numbers and underscores.');
      nameInput.focus();
      return;
    }
    const result = normalise(name, valueInput.value);
    if ('error' in result) {
      showProblem(result.error);
      valueInput.focus();
      return;
    }
    const replacing = name in custom;
    store.updateConfig((config) => void (config.customFlags[name] = result.value));
    announce(replacing ? `Changed ${name} to ${result.value}.` : `Added ${name}.`);
    nameInput.value = '';
    valueInput.value = '';
    updateHint();
    nameInput.focus();
  });

  // ---------- table ----------

  const tableBody = h('tbody', null);
  const table = h(
    'table',
    { class: 'flagtable editor' },
    h(
      'thead',
      null,
      h(
        'tr',
        null,
        h('th', { scope: 'col' }, 'Flag'),
        h('th', { scope: 'col' }, 'Value'),
        h('th', { scope: 'col' }, 'What happens to it'),
        h('th', { scope: 'col' }, h('span', { class: 'visually-hidden' }, 'Remove')),
      ),
    ),
    tableBody,
  );
  const tableEmpty = h('p', { class: 'empty' });
  const count = h('span', { class: 'sub' });

  function valueCell(row: Row): HTMLElement {
    if (!row.mine) return h('td', null, row.value);
    const input = h('input', {
      type: 'text',
      class: 'input cellinput',
      spellcheck: 'false',
      autocomplete: 'off',
      value: row.value,
      'aria-label': `Value of ${row.name}`,
    });
    const commit = () => {
      if (input.value.trim() === row.value) return;
      const result = normalise(row.name, input.value);
      if ('error' in result) {
        announce(result.error);
        input.value = row.value;
        return;
      }
      store.updateConfig((config) => void (config.customFlags[row.name] = result.value));
      announce(`Changed ${row.name} to ${result.value}.`);
    };
    input.addEventListener('change', commit);
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') input.blur();
      if (event.key === 'Escape') {
        input.value = row.value;
        input.blur();
      }
    });
    return h('td', null, input);
  }

  function removeCell(row: Row): HTMLElement {
    if (!row.mine) return h('td', null);
    const remove = button('Remove', () => {
      store.updateConfig((config) => void delete config.customFlags[row.name]);
      announce(`Removed ${row.name}.`);
      search.focus();
    });
    remove.setAttribute('aria-label', `Remove ${row.name}`);
    return h('td', { class: 'cellaction' }, remove);
  }

  function renderRows(): void {
    const shown = query === '' ? rows : rows.filter((row) => `${row.name} ${row.value}`.toLowerCase().includes(query));
    fill(
      tableBody,
      ...shown.map((row) =>
        h(
          'tr',
          { class: row.status === 'denied' ? 'denied' : null },
          h('th', { scope: 'row', class: 'flagname' }, row.name),
          valueCell(row),
          h('td', { class: 'flagfate' }, statusText[row.status]),
          removeCell(row),
        ),
      ),
    );
    table.hidden = shown.length === 0;
    tableEmpty.hidden = shown.length > 0;
    if (rows.length === 0) {
      setText(tableEmpty, 'No flags yet. Add one below, import a list, or turn on a graphics setting on the Performance page.');
    } else if (shown.length === 0) {
      setText(tableEmpty, `No flag matches "${search.value.trim()}".`);
    }
    const mine = rows.filter((row) => row.mine).length;
    setText(count, `${plural(rows.length, 'flag', 'flags')}, ${mine} of them yours`);
  }

  const listed = h(
    'section',
    { class: 'group' },
    h('header', null, h('h2', null, 'Flags'), count),
    toolbar,
    h('div', { class: 'rows' }, table, tableEmpty),
    status,
  );

  const adding = h('section', { class: 'group' }, h('header', null, h('h2', null, 'Add a flag')), form);

  const el = h(
    'section',
    { class: 'page', id: 'flags' },
    pageHead(
      'Flags',
      "Add any flag, or import a whole list as JSON. Featherstrap writes every one exactly as given. Roblox itself only uses the flags on its allowlist and denies the rest; this page reads Roblox's log after each launch and shows which ones it denied.",
    ),
    master,
    listed,
    adding,
  );

  // ---------- sync ----------

  let signature = '';
  let allowSignature = '';

  function sync(state: AppState): void {
    allowlist = state.allowlist;
    custom = state.config.customFlags;
    const enabled = state.config.flagsEnabled;
    const allowed = new Set(allowlist.map((flag) => flag.name));

    enabledSwitch.set(enabled);
    setText(
      enabledNote,
      enabled
        ? 'Flags from this page and from your Performance settings are written to Roblox before each launch.'
        : "Nothing is written and the flag file is removed, so Roblox runs on its own defaults. Your list below is kept.",
    );

    const nextAllow = allowlist.map((flag) => flag.name).join(',');
    if (nextAllow !== allowSignature) {
      allowSignature = nextAllow;
      fill(nameOptions, ...allowlist.map((flag) => h('option', { value: flag.name })));
    }
    updateHint();

    const report = state.flagReport;
    const written = new Set(report.written);
    const denied = new Set(report.denied);
    const fate = (name: string): Status => {
      if (report.checked && written.has(name)) return denied.has(name) ? 'denied' : 'used';
      return allowed.has(name) ? 'unchecked-listed' : 'unchecked-unlisted';
    };

    // Everything that will be written, plus (when the switch is off) the user's own list.
    const names = new Set([...Object.keys(state.effectiveFlags), ...Object.keys(custom)]);
    rows = [...names]
      .sort((a, b) => a.localeCompare(b))
      .map((name) => {
        const mine = name in custom;
        return {
          name,
          value: mine ? (custom[name] as string) : (state.effectiveFlags[name] as string),
          status: mine ? fate(name) : ('preset' as Status),
          mine,
        };
      });

    const mineCount = Object.keys(custom).length;
    exportButton.disabled = mineCount === 0;
    copyButton.disabled = mineCount === 0;
    deleteButton.disabled = mineCount === 0;

    const next = JSON.stringify([rows, enabled]);
    if (next !== signature) {
      signature = next;
      renderRows();
    }
  }

  return { el, sync };
}
