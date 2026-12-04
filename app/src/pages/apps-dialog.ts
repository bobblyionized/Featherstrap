// The "Choose apps" dialog: pick running apps, either to slow down (efficiency mode)
// or to pause (freeze) while Roblox is open.

import * as api from '../api';
import type { ProcessInfo } from '../api';
import { fill, h, uid } from '../dom';
import { button, formatMemory } from '../ui';

// Slowing these down would defeat the point.
const never = /^(roblox|featherstrap)/i;

export interface AppsDialogText {
  title: string;
  description: string;
}

const slowDownText: AppsDialogText = {
  title: 'Choose apps to slow down',
  description:
    'Checked apps keep running in efficiency mode while Roblox is open. Nothing is closed, and they go back to normal when you quit Roblox.',
};

export const pauseText: AppsDialogText = {
  title: 'Choose apps to pause',
  description:
    "Checked apps are frozen while Roblox is open, so the memory they hold goes to Roblox. They carry on where they left off when you quit. Don't pick anything you use while playing, such as a voice call.",
};

export function openAppsDialog(
  chosen: string[],
  onDone: (apps: string[]) => void,
  text: AppsDialogText = slowDownText,
): void {
  const titleId = uid('dialog-title');
  const descId = uid('dialog-desc');
  const picked = new Map<string, string>(chosen.map((name) => [name.toLowerCase(), name]));

  const list = h('div', { class: 'applist' }, h('p', { class: 'sub pad' }, "Looking at what's running."));
  const count = h('p', { class: 'sub', role: 'status' });
  const done = button('Done', () => finish(true), 'primary');

  const dialog = h(
    'dialog',
    { class: 'dialog', 'aria-labelledby': titleId, 'aria-describedby': descId },
    // The padding lives on this inner box, so a click that lands on the
    // <dialog> element itself can only be a click on the dimmed backdrop.
    h(
      'div',
      { class: 'dialog-body' },
      h('h2', { id: titleId }, text.title),
      h(
        'p',
        { class: 'sub', id: descId },
        text.description,
      ),
      list,
      h('div', { class: 'dialog-foot' }, count, button('Cancel', () => finish(false)), done),
    ),
  );

  function finish(save: boolean): void {
    if (save) onDone([...picked.values()]);
    dialog.close();
  }

  function updateCount(): void {
    const n = picked.size;
    count.textContent = n === 0 ? 'No apps chosen' : n === 1 ? '1 app chosen' : `${n} apps chosen`;
  }

  function row(name: string, detail: string, memory: string): HTMLElement {
    const key = name.toLowerCase();
    const box = h('input', { type: 'checkbox', class: 'check' });
    box.checked = picked.has(key);
    box.addEventListener('change', () => {
      if (box.checked) picked.set(key, name);
      else picked.delete(key);
      updateCount();
    });
    return h(
      'label',
      { class: 'app' },
      box,
      h('span', { class: 'app-name' }, name),
      h('span', { class: 'app-detail' }, detail),
      h('span', { class: 'app-memory' }, memory),
    );
  }

  function render(processes: ProcessInfo[]): void {
    const running = processes.filter((p) => !never.test(p.name));
    const seen = new Set(running.map((p) => p.name.toLowerCase()));
    const rows = running.map((p) =>
      row(p.name, p.count > 1 ? `${p.count} processes` : '', formatMemory(p.memoryMb)),
    );
    for (const [key, name] of picked) {
      if (!seen.has(key)) rows.push(row(name, 'Not running right now', ''));
    }
    if (rows.length === 0) {
      fill(list, h('p', { class: 'sub pad' }, 'Nothing else is running.'));
    } else {
      fill(list, ...rows);
    }
  }

  dialog.addEventListener('close', () => dialog.remove());
  // A click on the dimmed area outside the dialog closes it without saving.
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog) finish(false);
  });

  document.body.appendChild(dialog);
  updateCount();
  dialog.showModal();

  api.listProcesses().then(render, (error: unknown) => {
    fill(list, h('p', { class: 'sub pad' }, `Couldn't list running apps. ${api.errorText(error)}`));
  });
}
