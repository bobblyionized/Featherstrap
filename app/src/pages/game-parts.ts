// Pieces shared by the Home page and the game sheet: how numbers and dates are
// worded, and the picture box that never shows a broken image.

import type { Game } from '../api';
import { h, icon } from '../dom';
import * as icons from '../icons';

const units: [string, number][] = [
  ['B', 1e9],
  ['M', 1e6],
  ['K', 1e3],
];

/** 12, 999, 1.2K, 49.1K, 900K, 1.3M, 12.4B */
export function compactCount(count: number): string {
  const n = Math.max(0, Math.round(count));
  if (n < 1000) return String(n);
  for (let i = 0; i < units.length; i++) {
    const [suffix, size] = units[i] as [string, number];
    if (n < size) continue;
    const value = n / size;
    const text = value < 100 ? String(Math.round(value * 10) / 10) : String(Math.round(value));
    // 999,950 would read "1000K"; move it up to the next unit instead.
    const bigger = units[i - 1];
    if (Number(text) >= 1000 && bigger) return `1${bigger[0]}`;
    return `${text}${suffix}`;
  }
  return String(n);
}

/** 49,113 */
export function fullCount(count: number): string {
  return Math.max(0, Math.round(count)).toLocaleString('en-US');
}

/** "49.1K playing", or null when Roblox gave no number. */
export function playingText(game: Pick<Game, 'playing'>): string | null {
  return game.playing === null ? null : `${compactCount(game.playing)} playing`;
}

/** "78% like it", or null when the game has no votes yet. */
export function likeText(game: Pick<Game, 'likePercent'>): string | null {
  if (game.likePercent === null) return null;
  return `${Math.round(Math.min(100, Math.max(0, game.likePercent)))}% like it`;
}

const DAY = 24 * 60 * 60 * 1000;

function ago(count: number, unit: string): string {
  return `Updated ${count} ${unit}${count === 1 ? '' : 's'} ago`;
}

/** "Updated 3 days ago". Null when there is no date, or it cannot be read. */
export function updatedText(iso: string | null, now: number = Date.now()): string | null {
  if (!iso) return null;
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return null;
  const days = Math.floor((now - then) / DAY);
  if (days <= 0) return 'Updated today';
  if (days === 1) return 'Updated yesterday';
  if (days < 14) return ago(days, 'day');
  if (days < 60) return ago(Math.floor(days / 7), 'week');
  if (days < 365) return ago(Math.floor(days / 30), 'month');
  return ago(Math.floor(days / 365), 'year');
}

/**
 * A fixed-size picture box. The drawn brick sits underneath, so it is what
 * shows while the picture loads, when there is none, and when it fails.
 */
export function picture(
  url: string | null,
  width: number,
  height: number,
  className: string,
  fallback: string = icons.noPicture,
): HTMLElement {
  const box = h('span', { class: className }, icon(fallback));
  if (url) {
    // The name is always written next to the picture, so the alt text is empty.
    // `src` goes last so the picture is already marked lazy when loading starts.
    const img = h('img', {
      alt: '',
      width,
      height,
      loading: 'lazy',
      decoding: 'async',
      referrerpolicy: 'no-referrer',
      draggable: 'false',
      src: url,
    });
    img.addEventListener('error', () => img.remove(), { once: true });
    box.appendChild(img);
  }
  return box;
}
