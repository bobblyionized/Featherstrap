// Shared building blocks: page heads, setting groups, rows, switches, selects.
// Each block is built once and then kept in step with the state through sync().

import type { AppState } from './api';
import { h, setText, uid } from './dom';
import type { Child } from './dom';

export interface Part {
  el: HTMLElement;
  sync(state: AppState): void;
}

export interface Page extends Part {
  /** Called each time the page comes into view. */
  shown?(): void;
}

type Text = string | ((state: AppState) => string);

const read = (text: Text, state: AppState) => (typeof text === 'function' ? text(state) : text);

export function button(label: string, onClick: () => void, className = 'ghost'): HTMLButtonElement {
  return h('button', { type: 'button', class: className, onclick: onClick }, label);
}

/** Disables a button while its action runs, so a second click cannot stack up. */
export async function whileBusy(target: HTMLButtonElement, action: () => Promise<void>): Promise<void> {
  if (target.disabled) return;
  target.disabled = true;
  try {
    await action();
  } finally {
    target.disabled = false;
  }
}

export function pageHead(title: string, sub: Child): HTMLElement {
  return h('div', { class: 'head' }, h('div', null, h('h1', null, title), h('p', { class: 'sub' }, sub)));
}

export function group(title: string, note: string | null, parts: Part[]): Part {
  const rows = h('div', { class: 'rows' }, ...parts.map((part) => part.el));
  const el = h(
    'section',
    { class: 'group' },
    h('header', null, h('h2', null, title), note ? h('span', { class: 'sub' }, note) : null),
    rows,
  );
  return {
    el,
    sync(state) {
      for (const part of parts) part.sync(state);
    },
  };
}

export interface SwitchControl {
  el: HTMLButtonElement;
  set(on: boolean): void;
}

export function switchControl(
  labelledBy: string,
  describedBy: string | null,
  onChange: (on: boolean) => void,
): SwitchControl {
  const el = h('button', {
    type: 'button',
    class: 'switch',
    role: 'switch',
    'aria-checked': 'false',
    'aria-labelledby': labelledBy,
    'aria-describedby': describedBy,
  });
  el.addEventListener('click', () => {
    if (el.disabled) return;
    onChange(el.getAttribute('aria-checked') !== 'true');
  });
  return {
    el,
    set(on) {
      el.setAttribute('aria-checked', String(on));
    },
  };
}

export function switchRow(options: {
  name: string;
  desc: Text;
  get: (state: AppState) => boolean;
  set: (on: boolean) => void;
}): Part {
  const nameId = uid('name');
  const descId = uid('desc');
  const desc = h('p', { id: descId });
  const control = switchControl(nameId, descId, options.set);
  const el = h(
    'div',
    { class: 'row' },
    h('div', null, h('div', { class: 'name', id: nameId }, options.name), desc),
    control.el,
  );
  return {
    el,
    sync(state) {
      setText(desc, read(options.desc, state));
      control.set(options.get(state));
    },
  };
}

export interface Choice {
  value: string;
  label: string;
}

export function selectRow(options: {
  name: string;
  desc: Text;
  choices: (state: AppState) => Choice[];
  get: (state: AppState) => string;
  set: (value: string) => void;
}): Part {
  const id = uid('select');
  const descId = uid('desc');
  const desc = h('p', { id: descId });
  const select = h('select', { id, 'aria-describedby': descId });
  select.addEventListener('change', () => options.set(select.value));
  let signature = '';
  const el = h(
    'div',
    { class: 'row' },
    h('div', null, h('label', { for: id }, options.name), desc),
    select,
  );
  return {
    el,
    sync(state) {
      setText(desc, read(options.desc, state));
      const choices = options.choices(state);
      const next = choices.map((c) => `${c.value}\u0000${c.label}`).join('\u0001');
      if (next !== signature) {
        signature = next;
        select.replaceChildren(...choices.map((c) => h('option', { value: c.value }, c.label)));
      }
      const value = options.get(state);
      if (select.value !== value) select.value = value;
    },
  };
}

/** A row with a name, a sentence, and one or more buttons on the right. */
export function actionRow(options: { name: string; desc: Text; actions: HTMLElement[] }): Part {
  const desc = h('p', null);
  const el = h(
    'div',
    { class: 'row' },
    h('div', null, h('div', { class: 'name' }, options.name), desc),
    h('div', { class: 'row-actions' }, ...options.actions),
  );
  return {
    el,
    sync(state) {
      setText(desc, read(options.desc, state));
    },
  };
}

/** "412 MB", or "1.4 GB" once it passes a gigabyte. */
export function formatMemory(megabytes: number): string {
  if (megabytes >= 1024) return `${(megabytes / 1024).toFixed(1)} GB`;
  return `${Math.round(megabytes)} MB`;
}

/** "2256 × 1504" */
export function formatSize(width: number, height: number): string {
  return `${width} × ${height}`;
}

/** "a", "a and b", "a, b and c" */
export function joinList(items: string[]): string {
  if (items.length <= 1) return items.join('');
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`;
}
