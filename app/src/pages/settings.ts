import * as api from '../api';
import type { AppState, Corner, FolderKind } from '../api';
import { h, setText, uid } from '../dom';
import * as store from '../store';
import { button, group, pageHead, selectRow, switchRow, whileBusy } from '../ui';
import type { Page, Part } from '../ui';

const corners: { value: Corner; label: string }[] = [
  { value: 'top-left', label: 'Top left' },
  { value: 'top-right', label: 'Top right' },
  { value: 'bottom-left', label: 'Bottom left' },
  { value: 'bottom-right', label: 'Bottom right' },
];

function channelRow(): Part {
  const id = uid('channel');
  const descId = uid('desc');
  const input = h('input', {
    id,
    type: 'text',
    class: 'input',
    spellcheck: 'false',
    autocomplete: 'off',
    'aria-describedby': descId,
  });

  // Saved when you leave the box or press Enter, not on every keystroke.
  input.addEventListener('change', () => {
    const channel = input.value.trim() || 'production';
    input.value = channel;
    if (channel !== store.getState().config.channel) {
      store.updateConfig((config) => void (config.channel = channel));
    }
  });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') input.blur();
  });

  const el = h(
    'div',
    { class: 'row' },
    h(
      'div',
      null,
      h('label', { for: id }, 'Roblox channel'),
      h(
        'p',
        { id: descId },
        'Advanced. Leave this as production unless Roblox has put your account on another channel.',
      ),
    ),
    input,
  );

  return {
    el,
    sync(state) {
      if (document.activeElement !== input) input.value = state.config.channel;
    },
  };
}

function storageRow(): Part {
  const result = h('span', { role: 'status' });
  const clear = button('Clear old logs and old Roblox versions', () => {
    void whileBusy(clear, async () => {
      setText(result, ' Clearing.');
      try {
        const { freedMb } = await api.cleanCache();
        if (freedMb <= 0) setText(result, ' Nothing to clear.');
        else if (freedMb < 1) setText(result, ' Freed less than 1 MB.');
        else if (freedMb >= 1024) setText(result, ` Freed ${(freedMb / 1024).toFixed(1)} GB.`);
        else setText(result, ` Freed ${Math.round(freedMb)} MB.`);
      } catch (error) {
        setText(result, '');
        store.reportError(error);
      }
    });
  });
  const el = h(
    'div',
    { class: 'row' },
    h(
      'div',
      null,
      h('div', { class: 'name' }, 'Free up disk space'),
      h(
        'p',
        null,
        'Deletes old Roblox log files and Roblox versions that a newer one has replaced.',
        result,
      ),
    ),
    clear,
  );
  return { el, sync() {} };
}

function foldersRow(): Part {
  const open = (which: FolderKind) => () => {
    api.openFolder(which).catch(store.reportError);
  };
  const el = h(
    'div',
    { class: 'row' },
    h(
      'div',
      null,
      h('div', { class: 'name' }, 'Folders'),
      h('p', null, 'Where Featherstrap keeps Roblox and its logs. They open in File Explorer.'),
    ),
    h(
      'div',
      { class: 'row-actions' },
      button('Open install folder', open('install')),
      button('Open logs folder', open('logs')),
    ),
  );
  return { el, sync() {} };
}

function aboutRow(): Part {
  const name = h('div', { class: 'name' });
  const el = h(
    'div',
    { class: 'row' },
    h(
      'div',
      null,
      name,
      h(
        'p',
        null,
        'Featherstrap updates itself when a new version is out. It starts the official Roblox client and never modifies it.',
      ),
    ),
  );
  return {
    el,
    sync(state) {
      setText(name, `Featherstrap ${state.appVersion}`);
    },
  };
}

export function createSettings(): Page {
  const groups = [
    group('Launching', null, [
      switchRow({
        name: 'Use Featherstrap when I click Play on roblox.com',
        desc: 'Turning this off hands roblox.com back to the normal Roblox launcher.',
        get: (state) => state.protocolRegistered,
        set: (on) => void store.setProtocol(on),
      }),
      switchRow({
        name: 'Allow more than one Roblox window',
        desc: 'Unofficial. Teleports between games can break while more than one window is open.',
        get: (state) => state.config.multiInstance,
        set: (on) => store.updateConfig((config) => void (config.multiInstance = on)),
      }),
      switchRow({
        name: 'Come back to Featherstrap when I leave a game',
        desc: "Leaving a game closes Roblox and reopens Featherstrap on Home, so Roblox's own home screen is skipped. Turn this off to stay in Roblox.",
        get: (state) => state.config.returnHome === true,
        set: (on) => store.updateConfig((config) => void (config.returnHome = on)),
      }),
      channelRow(),
    ]),
    group('Performance readout', null, [
      switchRow({
        name: 'Performance readout',
        desc: 'Shows FPS, frame time, CPU, graphics and memory use in a corner of the Roblox window.',
        get: (state) => state.config.overlay.enabled,
        set: (on) => store.updateConfig((config) => void (config.overlay.enabled = on)),
      }),
      selectRow({
        name: 'Readout corner',
        desc: 'Pick the corner where it hides the least of your game.',
        choices: () => corners,
        get: (state) => state.config.overlay.corner,
        set: (value) => store.updateConfig((config) => void (config.overlay.corner = value as Corner)),
      }),
    ]),
    group('Storage', null, [storageRow(), foldersRow()]),
    group('About', null, [aboutRow()]),
  ];

  const el = h(
    'section',
    { class: 'page', id: 'settings' },
    pageHead('Settings', 'How Featherstrap starts Roblox, and where it keeps things.'),
    ...groups.map((g) => g.el),
  );

  return {
    el,
    sync(state: AppState) {
      for (const g of groups) g.sync(state);
    },
  };
}
