// Fonts ship inside the app, so it looks the same with no internet.
import '@fontsource-variable/bricolage-grotesque/opsz.css';
import '@fontsource-variable/figtree/wght.css';
import './styles.css';

import * as api from './api';
import { h, icon, setText } from './dom';
import * as icons from './icons';
import { createFlags } from './pages/flags';
import { createHome } from './pages/home';
import { createLaunchWindow } from './pages/launch';
import { createMods } from './pages/mods';
import { createPerformance } from './pages/performance';
import { createPlay } from './pages/play';
import { createSettings } from './pages/settings';
import * as store from './store';
import { button } from './ui';
import type { Page } from './ui';

type PageName = 'home' | 'play' | 'performance' | 'flags' | 'mods' | 'settings';

const app = document.getElementById('app') as HTMLElement;
if (!api.isTauri) document.documentElement.classList.add('preview');

if (location.hash === '#launch') {
  document.title = 'Starting Roblox';
  app.appendChild(createLaunchWindow());
} else {
  void startMainWindow();
}

async function startMainWindow(): Promise<void> {
  const drag = { 'data-tauri-drag-region': true };

  // Filled in once the state has loaded; the rail is on screen before that.
  let pages: Record<PageName, Page> | null = null;
  let current: PageName = 'home';

  // ---------- frame: rail and title bar ----------

  const railItems: { name: PageName; label: string; icon: string }[] = [
    { name: 'home', label: 'Home', icon: icons.railHome },
    { name: 'play', label: 'Play', icon: icons.railPlay },
    { name: 'performance', label: 'Performance', icon: icons.railPerformance },
    { name: 'flags', label: 'Flags', icon: icons.railFlags },
    { name: 'mods', label: 'Mods', icon: icons.railMods },
    { name: 'settings', label: 'Settings', icon: icons.railSettings },
  ];
  const railButtons = new Map<PageName, HTMLButtonElement>();
  for (const item of railItems) {
    railButtons.set(
      item.name,
      h('button', { type: 'button', onclick: () => show(item.name) }, icon(item.icon), item.label),
    );
  }
  const rail = h(
    'nav',
    { class: 'rail', 'aria-label': 'Pages' },
    icon(icons.mark),
    railButtons.get('home'),
    railButtons.get('play'),
    railButtons.get('performance'),
    railButtons.get('flags'),
    railButtons.get('mods'),
    h('span', { class: 'spacer' }),
    railButtons.get('settings'),
  );

  const titlebar = h(
    'div',
    { class: 'titlebar', ...drag },
    h('span', drag, 'Featherstrap'),
    h(
      'div',
      { class: 'controls' },
      h('button', { type: 'button', 'aria-label': 'Minimize', onclick: api.minimizeWindow }, icon(icons.minimize)),
      h('button', { type: 'button', class: 'close', 'aria-label': 'Close', onclick: api.closeWindow }, icon(icons.close)),
    ),
  );

  const pagesEl = h('main', { class: 'pages' });

  // The app updates itself; this slim bar only says so while it happens.
  const updateTitle = h('p', { class: 'update-title' });
  const updateMessage = h('p', { class: 'sub' });
  const updateBar = h('div', { class: 'updatebar', role: 'status', hidden: true }, updateTitle, updateMessage);
  let updateTimer: number | undefined;
  void api.onUpdateStatus((status) => {
    window.clearTimeout(updateTimer);
    const message = status.message?.trim() ?? '';
    if (status.state === 'downloading' || status.state === 'installing') {
      setText(updateTitle, status.version ? `Updating Featherstrap to ${status.version}` : 'Updating Featherstrap');
      setText(updateMessage, message);
      updateMessage.hidden = message === '';
      updateBar.classList.remove('quiet');
      updateBar.hidden = false;
    } else if (status.state === 'error') {
      // Said once, quietly, then taken away. The next start tries again.
      setText(updateTitle, message || "Featherstrap couldn't update itself this time.");
      updateMessage.hidden = true;
      updateBar.classList.add('quiet');
      updateBar.hidden = false;
      updateTimer = window.setTimeout(() => {
        updateBar.hidden = true;
      }, 9000);
    } else {
      updateBar.hidden = true; // "checking" and "none" show nothing
    }
  });

  // One line at the bottom for anything that went wrong.
  const toastText = h('p', null);
  const toast = h(
    'div',
    { class: 'toast', role: 'alert', hidden: true },
    toastText,
    button('Dismiss', () => {
      toast.hidden = true;
    }),
  );
  store.onError((message) => {
    toastText.textContent = message;
    toast.hidden = false;
  });

  const main = h('div', { class: 'main' }, titlebar, updateBar, pagesEl, toast);
  const windowEl = h('div', { class: 'window' }, rail, main);
  app.appendChild(windowEl);

  // ---------- state ----------

  try {
    await store.load();
  } catch (error) {
    showStartupProblem(pagesEl, api.errorText(error));
    return;
  }

  // ---------- pages ----------

  const play = createPlay((name) => show(name));
  const built: Record<PageName, Page> = {
    // A game started from Home shows its progress on the Play page.
    home: createHome((again) => {
      show('play');
      play.showStartedLaunch(again);
    }),
    play,
    performance: createPerformance(),
    flags: createFlags(),
    mods: createMods(),
    settings: createSettings(),
  };
  pages = built;

  for (const page of Object.values(built)) {
    page.el.hidden = true;
    pagesEl.appendChild(page.el);
  }

  function show(name: PageName): void {
    if (!pages) return;
    current = name;
    for (const [pageName, railButton] of railButtons) {
      if (pageName === name) railButton.setAttribute('aria-current', 'page');
      else railButton.removeAttribute('aria-current');
    }
    for (const [pageName, page] of Object.entries(pages)) page.el.hidden = pageName !== name;
    const page = pages[name];
    page.sync(store.getState());
    page.el.scrollTop = 0;
    page.shown?.();
  }

  // Only the page on screen is kept in step; the others catch up when shown.
  store.subscribe((state) => built[current].sync(state));

  // The app opens on Home, Featherstrap's own front page for Roblox.
  show('home');

  // Ask Roblox for the latest version without holding up the first paint.
  void store.checkUpdate();
}

function showStartupProblem(container: HTMLElement, message: string): void {
  container.replaceChildren(
    h(
      'div',
      { class: 'startup' },
      h('h1', null, "Featherstrap couldn't load its settings"),
      h('p', { class: 'sub' }, message),
      button('Try again', () => location.reload(), 'primary'),
    ),
  );
}
