import * as api from '../api';
import type { AppState, Config, FrameCap, Preset, Renderer, Resolution } from '../api';
import { h, icon } from '../dom';
import * as icons from '../icons';
import * as store from '../store';
import { actionRow, button, formatSize, group, pageHead, selectRow, switchRow } from '../ui';
import type { Choice, Page, Part } from '../ui';
import { openAppsDialog, pauseText } from './apps-dialog';

type GraphicsSwitch = 'lowTextures' | 'noMsaa' | 'hideGrass' | 'simplifyDistant' | 'pauseVoxelizer';
type SessionSwitch = 'highPriority' | 'powerMode' | 'disableFso' | 'cleanLogs' | 'gameMode';

// A hand edit to graphics or session settings moves the preset to "custom".
const edit = (change: (config: Config) => void) => store.updateConfig(change, { manual: true });

function graphicsSwitch(key: GraphicsSwitch, name: string, desc: string): Part {
  return switchRow({
    name,
    desc,
    get: (state) => state.config.graphics[key],
    set: (on) => edit((config) => void (config.graphics[key] = on)),
  });
}

function sessionSwitch(key: SessionSwitch, name: string, desc: string): Part {
  return switchRow({
    name,
    desc,
    get: (state) => state.config.session[key],
    set: (on) => edit((config) => void (config.session[key] = on)),
  });
}

// ---------- presets ----------

const presetCards: { id: Exclude<Preset, 'custom'>; icon: string; name: string; desc: string }[] = [
  {
    id: 'maximum',
    icon: icons.presetMaximum,
    name: 'Maximum',
    desc: 'Featherweight, plus a lower screen resolution and no frame limit while you play. The biggest gain on integrated graphics; the picture is softer.',
  },
  {
    id: 'featherweight',
    icon: icons.presetFeatherweight,
    name: 'Featherweight',
    desc: 'Everything at its lightest. For integrated graphics and 8 GB of memory.',
  },
  {
    id: 'balanced',
    icon: icons.presetBalanced,
    name: 'Balanced',
    desc: 'Smaller textures and no anti-aliasing. Keeps grass and distant detail.',
  },
  {
    id: 'off',
    icon: icons.presetOff,
    name: 'Off',
    desc: "Roblox's own defaults. Featherstrap only updates and launches.",
  },
];

function presetPicker(): Part {
  const cards = presetCards.map((card) => {
    const el = h(
      'button',
      { type: 'button', class: 'preset', role: 'radio', 'aria-checked': 'false' },
      icon(card.icon),
      h('strong', null, card.name),
      h('span', null, card.desc),
    );
    el.addEventListener('click', () => void store.applyPreset(card.id));
    return { id: card.id, el };
  });

  const groupEl = h(
    'div',
    { class: 'presets', role: 'radiogroup', 'aria-label': 'Preset' },
    ...cards.map((card) => card.el),
  );

  // Arrow keys move between the cards. Enter or Space picks the focused one;
  // a preset overwrites the settings below, so moving focus alone never does.
  groupEl.addEventListener('keydown', (event) => {
    const index = cards.findIndex((card) => card.el === document.activeElement);
    if (index < 0) return;
    let next = index;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = (index + 1) % cards.length;
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') next = (index + cards.length - 1) % cards.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = cards.length - 1;
    else return;
    event.preventDefault();
    for (const card of cards) card.el.tabIndex = -1;
    const target = cards[next];
    if (target) {
      target.el.tabIndex = 0;
      target.el.focus();
    }
  });

  const customLine = h(
    'p',
    { class: 'custom-line', hidden: true },
    h('b', null, 'Custom:'),
    " you've changed settings by hand. Pick a preset to start over from it.",
  );

  const el = h('div', null, groupEl, customLine);

  return {
    el,
    sync(state) {
      const active = state.config.preset;
      // Exactly one card is reachable with Tab: the focused one, else the
      // chosen one, else the first.
      const focused = cards.find((card) => card.el === document.activeElement);
      const chosen = cards.find((card) => card.id === active);
      const stop = focused ?? chosen ?? cards[0];
      for (const card of cards) {
        card.el.setAttribute('aria-checked', String(card.id === active));
        card.el.tabIndex = card === stop ? 0 : -1;
      }
      customLine.hidden = active !== 'custom';
    },
  };
}

// ---------- selects ----------

const qualityChoices: Choice[] = [
  { value: '0', label: 'Choose in game' },
  { value: '1', label: 'Lowest' },
  { value: '4', label: 'Low' },
  { value: '10', label: 'Medium' },
  { value: '16', label: 'High' },
  { value: '21', label: 'Highest' },
];

const rendererChoices: { value: Renderer; label: string }[] = [
  { value: 'auto', label: 'Automatic' },
  { value: 'd3d11', label: 'Direct3D 11' },
  { value: 'vulkan', label: 'Vulkan' },
  { value: 'opengl', label: 'OpenGL' },
];

const frameCaps: FrameCap[] = [60, 120, 144, 240, 0];

const sizeKey = (size: Resolution) => `${size.width}x${size.height}`;

// ---------- page ----------

// ---------- texture packs (looks) ----------

const costLabel: Record<string, string> = { free: 'Free', light: 'Light', medium: 'Costs frames', heavy: 'Heavy' };

function packPicker(): Part {
  let packs: import('../api').Pack[] = [];
  let requested = false;
  let selected = '';

  const row = h('div', { class: 'packs', role: 'radiogroup', 'aria-label': 'Texture pack' });
  const note = h('p', { class: 'sub packnote' });

  function render(): void {
    const cards = packs.map((pack) => {
      const chosen = pack.id === selected;
      const card = h(
        'button',
        { type: 'button', class: 'packcard', role: 'radio', 'aria-checked': chosen ? 'true' : 'false' },
        h('span', { class: `cost-dot cost-${pack.cost}`, 'aria-hidden': 'true' }),
        h('strong', null, pack.name),
        h('span', { class: 'packdesc' }, pack.description),
        h('span', { class: 'packcost' }, costLabel[pack.cost] ?? pack.cost),
      );
      card.addEventListener('click', () => edit((config) => void (config.pack = pack.id)));
      return card;
    });
    row.replaceChildren(...cards);
  }

  return {
    el: h(
      'section',
      { class: 'group' },
      h(
        'header',
        null,
        h('h2', null, 'Look'),
        h('span', { class: 'sub' }, 'Changes live in game. Textures and quality apply next launch.'),
      ),
      row,
      note,
    ),
    sync(state) {
      if (!requested) {
        requested = true;
        void api.packsList().then((list) => {
          packs = list;
          render();
        });
      }
      if (state.config.pack !== selected) {
        selected = state.config.pack;
        render();
      }
      const current = packs.find((p) => p.id === selected);
      if (current && (current.cost === 'medium' || current.cost === 'heavy')) {
        note.textContent = `${current.name} draws effects over the game, which costs some frames on this PC.`;
        note.hidden = false;
      } else {
        note.hidden = true;
      }
    },
  };
}

export function createPerformance(): Page {
  let modes: Resolution[] | null = null;
  let modesRequested = false;

  const presets = presetPicker();
  const look = packPicker();

  const motionBlur = switchRow({
    name: 'Motion blur',
    desc: 'Blends each frame with the ones before it, like Minecraft clients. Drawn over the game from outside; it costs a little and adds about one frame of delay. You can also toggle it from the in-game panel.',
    get: (state) => state.config.motionBlur.enabled,
    set: (on) => store.updateConfig((config) => void (config.motionBlur.enabled = on)),
  });

  const graphics = group('Graphics', "Written to Roblox's settings before launch", [
    graphicsSwitch(
      'lowTextures',
      'Lowest texture quality',
      'Frees graphics memory, which this PC shares with everything else. Surfaces look blurrier up close.',
    ),
    graphicsSwitch(
      'noMsaa',
      'Turn off anti-aliasing',
      'Edges look rougher. The graphics chip draws each frame once instead of several times.',
    ),
    graphicsSwitch('hideGrass', 'Hide grass', 'Removes terrain grass in games that use it.'),
    graphicsSwitch(
      'simplifyDistant',
      'Simplify distant shapes sooner',
      'Far-away models switch to their low-detail versions closer to you.',
    ),
    graphicsSwitch(
      'pauseVoxelizer',
      'Freeze lighting updates',
      'Roblox stops recalculating light and shadow as things move. Lighting can look out of date.',
    ),
    selectRow({
      name: 'Graphics quality',
      desc: 'Locks the quality level, whatever the slider in the Roblox menu says. Lowest also shortens how far you can see.',
      choices: (state) => {
        const level = state.config.graphics.qualityLevel;
        const known = qualityChoices.some((choice) => choice.value === String(level));
        return known ? qualityChoices : [...qualityChoices, { value: String(level), label: `Level ${level}` }];
      },
      get: (state) => String(state.config.graphics.qualityLevel),
      set: (value) => edit((config) => void (config.graphics.qualityLevel = Number(value))),
    }),
    selectRow({
      name: 'Graphics engine',
      desc: "Automatic lets Roblox pick. Try another only if Roblox stutters or won't start; the wrong one can be slower.",
      choices: () => rendererChoices,
      get: (state) => state.config.graphics.renderer,
      set: (value) => edit((config) => void (config.graphics.renderer = value as Renderer)),
    }),
    selectRow({
      name: 'Frame rate limit',
      desc: '240 is the highest Roblox officially supports. No limit goes past it, which Roblox does not support and which can upset physics in some games. Your screen shows only as many frames as its refresh rate; the rest cut input delay and make the PC run hotter.',
      choices: () => frameCaps.map((cap) => ({ value: String(cap), label: cap === 0 ? 'No limit' : String(cap) })),
      get: (state) => String(state.config.graphics.frameCap),
      set: (value) => edit((config) => void (config.graphics.frameCap = Number(value) as FrameCap)),
    }),
  ]);

  const chooseApps = button('Choose apps', () => {
    openAppsDialog(store.getState().config.session.ecoApps, (apps) => {
      edit((config) => void (config.session.ecoApps = apps));
    });
  });

  const choosePaused = button('Choose apps', () => {
    openAppsDialog(
      store.getState().config.session.pauseApps,
      (apps) => {
        edit((config) => void (config.session.pauseApps = apps));
      },
      pauseText,
    );
  });

  const windows = group('Windows, while Roblox runs', 'Put back when you quit Roblox', [
    sessionSwitch('highPriority', 'Give Roblox high priority', 'Windows schedules Roblox ahead of other apps.'),
    sessionSwitch(
      'powerMode',
      'Best-performance power mode',
      'Your power plan stays selected. Only the power mode changes, and the PC may run warmer.',
    ),
    sessionSwitch(
      'gameMode',
      'Windows Game Mode',
      'Turns Game Mode on while you play, in case a tweak tool switched it off. Windows then holds back updates and background work. The gain is small and has not been measured on this PC.',
    ),
    actionRow({
      name: 'Pause apps while Roblox runs',
      desc: (state) => {
        const n = state.config.session.pauseApps.length;
        if (n === 0) {
          return 'No apps chosen. The ones you choose are frozen while you play, which hands their memory to Roblox and stops the long freezes on a PC that is short of memory. They carry on when you quit.';
        }
        const lead = n === 1 ? '1 app chosen. It is' : `${n} apps chosen. They are`;
        return `${lead} frozen while you play and carry on when you quit Roblox.`;
      },
      actions: [choosePaused],
    }),
    actionRow({
      name: 'Slow down background apps',
      desc: (state) => {
        const n = state.config.session.ecoApps.length;
        if (n === 0) return 'No apps chosen. The ones you choose keep running in efficiency mode and nothing is closed.';
        const lead = n === 1 ? '1 app chosen. It keeps' : `${n} apps chosen. They keep`;
        return `${lead} running in efficiency mode and nothing is closed.`;
      },
      actions: [chooseApps],
    }),
    sessionSwitch(
      'disableFso',
      'Turn off fullscreen optimizations',
      'Can cut input delay in fullscreen on some drivers.',
    ),
    selectRow({
      name: 'Lower the screen resolution while playing',
      desc: 'The biggest single saving on integrated graphics. Everything looks softer, and open windows may shift.',
      choices: (state) => {
        const { screen } = state.pc;
        const current = state.config.session.lowerResolution;
        const choices: Choice[] = [{ value: '', label: `Keep ${formatSize(screen.width, screen.height)}` }];
        const seen = new Set<string>([sizeKey(screen)]);
        const smaller = (modes ?? []).filter((mode) => mode.width * mode.height < screen.width * screen.height);
        // Keep a saved choice in the list even if the screen no longer offers it.
        for (const mode of current ? [...smaller, current] : smaller) {
          if (seen.has(sizeKey(mode))) continue;
          seen.add(sizeKey(mode));
          choices.push({ value: sizeKey(mode), label: formatSize(mode.width, mode.height) });
        }
        return choices;
      },
      get: (state) => {
        const current = state.config.session.lowerResolution;
        return current ? sizeKey(current) : '';
      },
      set: (value) =>
        edit((config) => {
          const [width, height] = value.split('x').map(Number);
          config.session.lowerResolution = width && height ? { width, height } : null;
        }),
    }),
    sessionSwitch(
      'cleanLogs',
      'Clear old Roblox logs before launch',
      'Deletes log files Roblox has left behind. Deleted logs are not put back.',
    ),
  ]);

  const onScreen = group('On screen', 'Drawn over the game while you play', [motionBlur]);

  const el = h(
    'section',
    { class: 'page', id: 'performance' },
    pageHead('Performance', 'Pick a preset and a look, then adjust anything below.'),
    presets.el,
    look.el,
    onScreen.el,
    graphics.el,
    windows.el,
  );

  function sync(state: AppState): void {
    presets.sync(state);
    look.sync(state);
    onScreen.sync(state);
    graphics.sync(state);
    windows.sync(state);
  }

  return {
    el,
    sync,
    shown() {
      if (modesRequested) return;
      modesRequested = true;
      api.listDisplayModes().then(
        (list) => {
          modes = list;
          sync(store.getState());
        },
        (error: unknown) => {
          modesRequested = false;
          store.reportError(error);
        },
      );
    },
  };
}
