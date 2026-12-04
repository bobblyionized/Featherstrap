// The small window shown when Roblox is started from roblox.com
// (index.html#launch). It only watches launch-progress; the backend starts the
// launch by itself.

import * as api from '../api';
import type { LaunchProgress } from '../api';
import { h, icon, setText } from '../dom';
import * as icons from '../icons';
import { button } from '../ui';

export function createLaunchWindow(): HTMLElement {
  const drag = { 'data-tauri-drag-region': true };

  const title = h('h1', drag, 'Starting Roblox');
  const stage = h('p', { class: 'stage', role: 'status', ...drag }, 'Getting ready.');
  const barFill = h('span', null);
  const bar = h(
    'div',
    { class: 'bar', role: 'progressbar', 'aria-label': 'Download progress', 'aria-valuemin': '0', 'aria-valuemax': '100' },
    barFill,
  );
  const closeButton = button('Close', api.closeWindow);
  closeButton.hidden = true;

  const el = h(
    'div',
    { class: 'launchwin', ...drag },
    h(
      'button',
      { type: 'button', class: 'winclose', 'aria-label': 'Close', onclick: api.closeWindow },
      icon(icons.close),
    ),
    h('div', { class: 'top', ...drag }, icon(icons.mark), title),
    stage,
    h('div', { class: 'foot', ...drag }, bar, closeButton),
  );

  function show(p: LaunchProgress): void {
    const failed = p.stage === 'error';
    el.classList.toggle('failed', failed);
    setText(title, failed ? "Roblox didn't start" : 'Starting Roblox');
    setText(stage, p.message);

    bar.hidden = failed;
    closeButton.hidden = !failed;
    if (failed) {
      closeButton.focus();
      return;
    }

    if (typeof p.fraction === 'number') {
      const fraction = Math.min(1, Math.max(0, p.fraction));
      barFill.style.transform = `scaleX(${fraction})`;
      bar.setAttribute('aria-valuenow', String(Math.round(fraction * 100)));
    } else {
      // These stages have nothing to measure. Before the download the bar is
      // empty; after it, it stays full.
      const past = p.stage === 'applying' || p.stage === 'starting' || p.stage === 'done';
      barFill.style.transform = `scaleX(${past ? 1 : 0})`;
      bar.removeAttribute('aria-valuenow');
    }
  }

  void api.onLaunchProgress(show);

  return el;
}
