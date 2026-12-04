// The game sheet: one game's picture, numbers and description, with Play and Pin.
// It opens straight away with what the card already knew and fills in the rest
// when home_game answers.

import * as api from '../api';
import type { Game, GameDetail } from '../api';
import { fill, h, icon, setText, uid } from '../dom';
import * as icons from '../icons';
import { button, whileBusy } from '../ui';
import { compactCount, fullCount, picture, updatedText } from './game-parts';

export interface SheetHost {
  isPinned(universeId: number): boolean;
  /** Pins or unpins, and resolves once Home shows the new state. Rejects when it fails. */
  setPinned(game: Game, pinned: boolean): Promise<void>;
  /**
   * Starts Roblox in this game. `started` runs once Roblox is on its way, just
   * before the app moves to the Play page. Rejects when the launch cannot start.
   */
  play(game: Game, started: () => void): Promise<void>;
}

interface Fact {
  value: string;
  label: string;
  exact?: string;
}

function facts(game: Game, detail: GameDetail | null): Fact[] {
  const list: Fact[] = [];
  const source = detail ?? game;
  if (source.playing !== null) list.push({ value: fullCount(source.playing), label: 'playing now' });
  if (source.likePercent !== null) {
    list.push({ value: `${Math.round(Math.min(100, Math.max(0, source.likePercent)))}%`, label: 'like it' });
  }
  if (!detail) return list;
  if (detail.visits !== null) {
    list.push({ value: compactCount(detail.visits), label: 'visits', exact: `${fullCount(detail.visits)} visits` });
  }
  if (detail.favorites !== null) {
    list.push({
      value: compactCount(detail.favorites),
      label: 'favorites',
      exact: `${fullCount(detail.favorites)} favorites`,
    });
  }
  if (detail.maxPlayers !== null) list.push({ value: fullCount(detail.maxPlayers), label: 'players per server' });
  if (detail.genre) list.push({ value: detail.genre, label: 'genre' });
  return list;
}

/** Tidies line endings and long runs of blank lines. The text stays plain text. */
function cleanDescription(text: string): string {
  return text
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function openGameSheet(game: Game, host: SheetHost): void {
  const titleId = uid('sheet-title');
  const descId = uid('sheet-desc');
  let closed = false;

  // ---------- top: picture, name, buttons ----------

  // Until the wide picture is known, the square icon sits in the middle of its box.
  const art = h('div', { class: 'sheet-art icon-only' }, picture(game.icon, 162, 162, 'thumb'));
  const title = h('h2', { id: titleId }, game.name);
  const by = h('p', { class: 'sub' });
  const updated = h('p', { class: 'sub' });
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });

  function showProblem(text: string | null): void {
    problem.hidden = text === null;
    problem.textContent = text ?? '';
  }

  const playButton = h(
    'button',
    { type: 'button', class: 'launch', autofocus: true, onclick: () => void play() },
    icon(icons.launchTriangle),
    'Play',
  );

  const pinLabel = h('span', null);
  const pinButton = h(
    'button',
    { type: 'button', class: 'ghost withicon pin-toggle', onclick: () => void togglePin() },
    icon(icons.pin),
    pinLabel,
  );

  function syncPin(): void {
    const pinned = host.isPinned(game.universeId);
    setText(pinLabel, pinned ? 'Unpin from Home' : 'Pin to Home');
    pinButton.classList.toggle('on', pinned);
  }

  async function play(): Promise<void> {
    showProblem(null);
    let failed = false;
    await whileBusy(playButton, async () => {
      try {
        await host.play(game, () => dialog.close());
      } catch (error) {
        failed = true;
        showProblem(`Roblox didn't start. ${api.errorText(error)}`);
      }
    });
    if (failed) playButton.focus();
  }

  async function togglePin(): Promise<void> {
    showProblem(null);
    const next = !host.isPinned(game.universeId);
    let failed = false;
    await whileBusy(pinButton, async () => {
      try {
        await host.setPinned(game, next);
      } catch (error) {
        failed = true;
        showProblem(`${next ? "Couldn't pin this game." : "Couldn't unpin this game."} ${api.errorText(error)}`);
      }
    });
    syncPin();
    if (failed) pinButton.focus();
  }

  const head = h(
    'div',
    { class: 'sheet-head' },
    title,
    by,
    updated,
    h('div', { class: 'sheet-actions' }, playButton, pinButton),
    problem,
  );

  // ---------- numbers ----------

  const factList = h('dl', { class: 'facts' });

  function showFacts(detail: GameDetail | null): void {
    const list = facts(game, detail);
    factList.hidden = list.length === 0;
    fill(
      factList,
      ...list.map((fact) =>
        h('div', { class: 'fact', title: fact.exact ?? null }, h('dt', null, fact.label), h('dd', null, fact.value)),
      ),
    );
  }

  // ---------- description ----------

  const about = h('div', { class: 'sheet-about' });

  function showLoading(): void {
    fill(about, h('p', { class: 'sub', role: 'status' }, 'Loading the details.'));
  }

  function showLoadProblem(message: string, focus: boolean): void {
    const retry = button('Try again', () => void load(true));
    fill(
      about,
      h(
        'div',
        { class: 'notice sheet-notice' },
        h('p', { role: 'alert' }, `Couldn't load this game's details. ${message}`),
        retry,
      ),
    );
    if (focus) retry.focus();
  }

  function showDescription(text: string): void {
    const clean = cleanDescription(text);
    if (clean === '') {
      fill(about, h('p', { class: 'sub' }, 'This game has no description.'));
      return;
    }
    // Plain text in a text node; the line breaks are kept by CSS.
    const desc = h('p', { class: 'desc clamped', id: descId }, clean);
    const toggle = h(
      'button',
      { type: 'button', class: 'ghost small', 'aria-expanded': 'false', 'aria-controls': descId, hidden: true },
      'Show more',
    );
    toggle.addEventListener('click', () => {
      const open = toggle.getAttribute('aria-expanded') !== 'true';
      toggle.setAttribute('aria-expanded', String(open));
      desc.classList.toggle('clamped', !open);
      setText(toggle, open ? 'Show less' : 'Show more');
    });
    fill(about, desc, toggle);
    // Only offer "Show more" when something is actually cut off.
    toggle.hidden = desc.scrollHeight <= desc.clientHeight + 1;
  }

  // ---------- dialog ----------

  const closeButton = h(
    'button',
    { type: 'button', class: 'iconbtn sheet-close', 'aria-label': 'Close', title: 'Close', onclick: () => dialog.close() },
    icon(icons.close),
  );

  const dialog = h(
    'dialog',
    { class: 'dialog sheet', 'aria-labelledby': titleId },
    // The padding lives on the inner box, so a click on the <dialog> itself is the backdrop.
    h('div', { class: 'sheet-body' }, h('div', { class: 'sheet-top' }, art, head), factList, about),
    closeButton,
  );

  function showDetail(detail: GameDetail): void {
    setText(title, detail.name || game.name);
    setText(by, detail.creator ? `By ${detail.creator}` : '');
    setText(updated, updatedText(detail.updated) ?? '');
    if (detail.wide) {
      art.classList.remove('icon-only');
      fill(art, picture(detail.wide, 288, 162, 'thumb'));
    }
    showFacts(detail);
    showDescription(detail.description);
  }

  /** `again` is true when "Try again" started it, and that button has just been replaced. */
  async function load(again = false): Promise<void> {
    showLoading();
    if (again) playButton.focus();
    try {
      const detail = await api.homeGame(game.universeId);
      if (!closed) showDetail(detail);
    } catch (error) {
      if (!closed) showLoadProblem(api.errorText(error), again);
    }
  }

  dialog.addEventListener('close', () => {
    closed = true;
    dialog.remove();
  });
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog) dialog.close();
  });

  syncPin();
  showFacts(null);
  document.body.appendChild(dialog);
  dialog.showModal();
  void load();
}
