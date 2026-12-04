import * as api from '../api';
import type { AppState, Config, LaunchProgress } from '../api';
import { fill, h, icon, setText } from '../dom';
import type { Child } from '../dom';
import { createFeather } from '../feather';
import * as icons from '../icons';
import * as store from '../store';
import { button, formatSize, joinList, whileBusy } from '../ui';
import type { Page } from '../ui';

// ---------- wording ----------

function sessionTweaks(config: Config): string[] {
  const s = config.session;
  const tweaks: string[] = [];
  if (s.highPriority) tweaks.push('high priority');
  if (s.powerMode) tweaks.push('best-performance power mode');
  if (s.gameMode) tweaks.push('Game Mode on');
  if (s.pauseApps.length === 1) tweaks.push('1 app paused');
  if (s.pauseApps.length > 1) tweaks.push(`${s.pauseApps.length} apps paused`);
  if (s.ecoApps.length === 1) tweaks.push('1 background app slowed');
  if (s.ecoApps.length > 1) tweaks.push(`${s.ecoApps.length} background apps slowed`);
  if (s.disableFso) tweaks.push('fullscreen optimizations off');
  if (s.lowerResolution) {
    tweaks.push(`screen at ${formatSize(s.lowerResolution.width, s.lowerResolution.height)}`);
  }
  if (s.cleanLogs) tweaks.push('old Roblox logs cleared');
  return tweaks;
}

/** The sentence under the headline. It is built from the settings, not from the preset's name. */
function heroSentence(state: AppState): string {
  const { config } = state;
  const g = config.graphics;
  const s = config.session;

  const down: string[] = [];
  if (g.lowTextures) down.push('textures');
  if (g.noMsaa) down.push('anti-aliasing');
  if (g.hideGrass) down.push('grass');
  if (g.simplifyDistant) down.push('distant detail');

  const windowsTouched = sessionTweaks(config).length > 0;
  const graphicsTouched = Object.keys(state.effectiveFlags).length > 0;

  if (!graphicsTouched && !windowsTouched) {
    return 'Nothing is turned down. Featherstrap only updates Roblox and starts it.';
  }

  const lead: Record<Config['preset'], string> = {
    maximum: 'Maximum is on.',
    featherweight: 'Featherweight is on.',
    balanced: 'Balanced is on.',
    off: 'The Off preset is selected.',
    custom: 'Your own settings are on.',
  };

  let graphics: string;
  if (down.length === 0) {
    graphics = graphicsTouched
      ? 'Your graphics settings are written before launch'
      : "Roblox keeps its own graphics defaults";
  } else {
    const list = joinList(down);
    const verb = down.length === 1 && down[0] !== 'textures' ? 'is' : 'are';
    graphics = `${list.charAt(0).toUpperCase()}${list.slice(1)} ${verb} turned down`;
  }

  let windows: string;
  if (s.highPriority || s.powerMode) {
    windows = 'Windows gives Roblox first call on this PC until you quit';
  } else if (windowsTouched) {
    windows = 'Windows is tuned for the session until you quit';
  } else {
    windows = 'Windows is left alone';
  }

  return `${lead[config.preset]} ${graphics}, and ${windows}.`;
}

function launchSteps(state: AppState): Child[][] {
  const { config, install } = state;
  const steps: Child[][] = [];

  if (install.installedVersion === null) {
    steps.push([h('b', null, 'Download Roblox,'), " which isn't installed on this PC yet."]);
  } else if (install.latestVersion !== null && !install.upToDate) {
    steps.push([h('b', null, 'Download the Roblox update'), ' that is waiting.']);
  } else {
    steps.push([h('b', null, 'Check for a Roblox update'), ' and download it if there is one.']);
  }

  if (Object.keys(state.effectiveFlags).length > 0) {
    steps.push([h('b', null, 'Write your graphics settings'), " into Roblox's own settings files."]);
  } else {
    steps.push([h('b', null, "Leave Roblox's graphics settings alone."), ' Nothing is turned down.']);
  }

  const tweaks = sessionTweaks(config);
  if (tweaks.length > 0) {
    steps.push([h('b', null, 'Tune Windows for the session:'), ` ${tweaks.join(', ')}.`]);
  } else {
    steps.push([h('b', null, 'Leave Windows alone.'), ' No session changes are switched on.']);
  }

  let extra = '';
  if (config.motionBlur.enabled && config.overlay.enabled) {
    extra = ' Motion blur and the performance readout stay on over the game.';
  } else if (config.motionBlur.enabled) {
    extra = ' Motion blur stays on over the game.';
  } else if (config.overlay.enabled) {
    extra = ' The performance readout stays on over the game.';
  }
  steps.push([h('b', null, 'Start Roblox and close this window'), ` so it stops using memory.${extra}`]);

  return steps;
}

/** "11th Gen Intel(R) Core(TM) i5-1145G7 @ 2.60GHz" becomes "Core i5-1145G7". */
export function shortCpu(cpu: string): string {
  const short = cpu
    .replace(/\((R|TM|C)\)/gi, ' ')
    .replace(/@.*$/, '')
    .replace(/\bwith\s+Radeon.*$/i, '')
    .replace(/\b\d+(st|nd|rd|th)\s+Gen\b/gi, '')
    .replace(/\b\d+-Core\b/gi, '')
    .replace(/\b(CPU|Processor)\b/gi, '')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/^(Intel|AMD)\s+/i, '');
  return short || cpu;
}

export function isIntegrated(gpu: string): boolean {
  if (/\bIntel\b/i.test(gpu)) return !/\bArc\b.*\b[AB]\d{3}/i.test(gpu);
  return /Radeon(\(TM\))?\s+(Graphics|Vega|R\d\s+Graphics)/i.test(gpu) || /\bVega\s+\d/i.test(gpu);
}

/** "Intel(R) Iris(R) Xe Graphics" becomes "Iris Xe". */
export function shortGpu(gpu: string): string {
  const short = gpu
    .replace(/\((R|TM|C)\)/gi, ' ')
    .replace(/\bGraphics\b/gi, '')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/^(Intel|AMD|NVIDIA)\s+/i, '');
  return short || gpu;
}

function formatRam(gb: number): string {
  return `${Number.isInteger(gb) ? gb : gb.toFixed(1)} GB`;
}

function channelLabel(channel: string): string {
  const name = channel.trim() || 'production';
  return `${name.charAt(0).toUpperCase()}${name.slice(1)} channel`;
}

// ---------- page ----------

export interface PlayPage extends Page {
  /**
   * Shows the progress of a launch that another page has already started
   * (Home's launch_place). `again` starts that same launch once more, for the
   * "Try again" button.
   */
  showStartedLaunch(again: () => Promise<void>): void;
}

export function createPlay(goTo: (page: 'performance') => void): PlayPage {
  // What "Try again" repeats: plain Roblox, or the game that Home started.
  let startRoblox: () => Promise<void> = api.launch;

  // idle hero
  const sentence = h('p', null);
  const launchButton = h(
    'button',
    {
      type: 'button',
      class: 'launch',
      onclick: () => {
        startRoblox = api.launch;
        void startLaunch();
      },
    },
    icon(icons.launchTriangle),
    'Launch Roblox',
  );
  const chips = h('div', { class: 'chips' });
  const idle = h(
    'div',
    { class: 'hero-idle' },
    sentence,
    h(
      'div',
      { class: 'actions' },
      launchButton,
      button("Change what's turned down", () => goTo('performance')),
    ),
    chips,
  );

  // launching hero
  const stage = h('p', { class: 'stage', role: 'status' });
  const barFill = h('span', null);
  const bar = h(
    'div',
    { class: 'bar', role: 'progressbar', 'aria-label': 'Download progress', 'aria-valuemin': '0', 'aria-valuemax': '100' },
    barFill,
  );
  const hint = h('p', { class: 'hint' }, 'This window closes once Roblox is running.');
  const retryButton = h(
    'button',
    { type: 'button', class: 'launch', onclick: () => void startLaunch() },
    'Try again',
  );
  const errorActions = h('div', { class: 'actions' }, retryButton, button('Back', () => showIdle(true)));
  const progress = h('div', { class: 'hero-progress', tabindex: '-1', hidden: true }, stage, bar, hint, errorActions);

  const hero = h(
    'div',
    { class: 'hero' },
    createFeather(),
    h('h1', null, 'Roblox, carrying less.'),
    idle,
    progress,
  );

  // roblox.com notice
  const protocolButton = button('Use Featherstrap for roblox.com', () => {
    void whileBusy(protocolButton, () => store.setProtocol(true));
  });
  const notice = h(
    'div',
    { class: 'notice', hidden: true },
    h('p', null, 'Clicking Play on roblox.com opens the normal Roblox launcher, not Featherstrap.'),
    protocolButton,
  );

  // below the hero
  const steps = h('ol', { class: 'steps' });
  const specs = h('dl', { class: 'specs' });
  const note = h('p', { class: 'note' });
  const below = h(
    'div',
    { class: 'below' },
    h('div', { class: 'panel' }, h('h2', null, 'When you launch'), steps),
    h('div', { class: 'panel' }, h('h2', null, 'This PC'), specs, note),
  );

  const el = h('section', { class: 'page', id: 'play' }, hero, notice, below);

  // ---------- launch ----------

  let resetTimer: number | undefined;

  function showIdle(focus: boolean): void {
    window.clearTimeout(resetTimer);
    progress.hidden = true;
    idle.hidden = false;
    if (focus) launchButton.focus();
  }

  function showProgress(p: LaunchProgress): void {
    window.clearTimeout(resetTimer);
    const wasHidden = progress.hidden;
    idle.hidden = true;
    progress.hidden = false;

    const failed = p.stage === 'error';
    progress.classList.toggle('failed', failed);
    setText(stage, p.message);

    const hasFraction = typeof p.fraction === 'number' && !failed;
    bar.hidden = !hasFraction;
    if (hasFraction) {
      const fraction = Math.min(1, Math.max(0, p.fraction as number));
      barFill.style.transform = `scaleX(${fraction})`;
      bar.setAttribute('aria-valuenow', String(Math.round(fraction * 100)));
    }

    hint.hidden = failed;
    errorActions.hidden = !failed;

    if (failed) retryButton.focus();
    else if (wasHidden) progress.focus();

    // The app exits by itself after "done". If it is still here a few seconds
    // later, go back to the normal hero instead of sitting on a finished bar.
    if (p.stage === 'done') resetTimer = window.setTimeout(() => showIdle(false), 3000);
  }

  async function startLaunch(): Promise<void> {
    showProgress({ stage: 'checking', message: 'Getting ready.', fraction: null });
    try {
      await store.flush(); // make sure the last change is saved before Roblox reads it
      await startRoblox();
    } catch (error) {
      showProgress({ stage: 'error', message: api.errorText(error), fraction: null });
    }
  }

  void api.onLaunchProgress(showProgress);

  // ---------- sync ----------

  function chip(text: string, tone?: 'ok' | 'info' | 'warn'): HTMLElement {
    return h('span', { class: tone ? `chip dot ${tone}` : 'chip' }, text);
  }

  function sync(state: AppState): void {
    const { config, install, pc } = state;

    setText(sentence, heroSentence(state));

    let status: HTMLElement;
    if (install.installedVersion === null) status = chip('Not installed yet', 'info');
    else if (install.error !== null) status = chip("Couldn't check for updates", 'warn');
    else if (install.latestVersion === null && store.isChecking()) status = chip('Checking for updates');
    else if (install.upToDate) status = chip('Up to date', 'ok');
    else status = chip('Update ready', 'info');
    if (install.error !== null) status.title = install.error;

    fill(
      chips,
      status,
      install.installedVersion !== null ? chip(install.installedVersion) : null,
      chip(channelLabel(config.channel)),
    );

    notice.hidden = state.protocolRegistered;

    fill(steps, ...launchSteps(state).map((parts) => h('li', null, h('span', null, ...parts))));

    const integrated = isIntegrated(pc.gpu);
    const spec = (term: string, value: string) => h('div', null, h('dt', null, term), h('dd', null, value));
    fill(
      specs,
      spec('Processor', shortCpu(pc.cpu)),
      spec('Graphics', integrated ? `${shortGpu(pc.gpu)}, integrated` : shortGpu(pc.gpu)),
      spec('Memory', integrated ? `${formatRam(pc.ramGb)}, shared` : formatRam(pc.ramGb)),
    );

    if (pc.onBattery) {
      fill(
        note,
        h('b', null, 'Plug in before you play.'),
        ' On battery this laptop gives the graphics chip less power.',
      );
      note.hidden = false;
    } else if (integrated) {
      fill(
        note,
        `Graphics memory comes out of the same ${formatRam(pc.ramGb)} as everything else, so closing other apps helps.`,
      );
      note.hidden = false;
    } else {
      note.hidden = true;
    }
  }

  return {
    el,
    sync,
    showStartedLaunch(again) {
      startRoblox = again;
      // The first launch-progress event may not have arrived yet.
      if (progress.hidden) showProgress({ stage: 'checking', message: 'Getting ready.', fraction: null });
      // Events that came in while this page was hidden could not move focus here.
      if (progress.classList.contains('failed')) retryButton.focus();
      else progress.focus();
    },
  };
}
