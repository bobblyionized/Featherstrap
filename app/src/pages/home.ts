// Home: Featherstrap's own front page for Roblox. Live games, search, the games
// you launched before and the ones you pinned, and, once signed in, your
// friends, favorites and Roblox's own recently played list. Everything here
// comes from the home_* and account_* commands; the page itself only loads
// thumbnail pictures.

import * as api from '../api';
import type { Account, Friend, Game, GameSort } from '../api';
import { fill, h, icon, setText, uid } from '../dom';
import * as icons from '../icons';
import * as store from '../store';
import { button, whileBusy } from '../ui';
import type { Page } from '../ui';
import { likeText, picture, playingText } from './game-parts';
import { openGameSheet } from './game-sheet';
import type { SheetHost } from './game-sheet';

const RELOAD_AFTER = 10 * 60 * 1000; // the backend keeps its copy of the feed this long
const SEARCH_DELAY = 350;
const ROW_LIMIT = 18;
const FRIEND_LIMIT = 24;
const RESULT_LIMIT = 30;
const HOLD_CARDS = 6;
const HOLD_ROWS = 3;

const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

function plural(n: number, one: string, many: string): string {
  return n === 1 ? `1 ${one}` : `${n} ${many}`;
}

/** Greys a button out without disabling it, so keyboard focus stays where it is. */
function setUnavailable(control: HTMLElement, unavailable: boolean): void {
  if (unavailable) control.setAttribute('aria-disabled', 'true');
  else control.removeAttribute('aria-disabled');
}

const isUnavailable = (control: HTMLElement) => control.getAttribute('aria-disabled') === 'true';

// ---------- arrow keys inside a row ----------

interface Roving {
  /** Call after the items change: the first one becomes the row's tab stop. */
  reset(): void;
}

/**
 * Makes a row (or the results grid) one stop for the Tab key. Left and Right
 * move between games, Home and End jump to the ends, and in a grid Up and Down
 * move between lines. Tab still reaches every button of the game in focus.
 */
function roving(container: HTMLElement, grid: boolean): Roving {
  let active: HTMLElement | null = null;

  const items = () => Array.from(container.querySelectorAll<HTMLElement>('[data-item]'));
  const setTabStop = (item: HTMLElement, on: boolean) => {
    for (const control of item.querySelectorAll('button')) control.tabIndex = on ? 0 : -1;
  };

  function activate(item: HTMLElement): void {
    if (item === active) return;
    if (active) setTabStop(active, false);
    setTabStop(item, true);
    active = item;
  }

  container.addEventListener('focusin', (event) => {
    const item = (event.target as Element).closest<HTMLElement>('[data-item]');
    if (item) activate(item);
  });

  container.addEventListener('keydown', (event) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const target = event.target as HTMLElement;
    const item = target.closest<HTMLElement>('[data-item]');
    if (!item) return;
    const all = items();
    const index = all.indexOf(item);
    let next = index;

    if (event.key === 'ArrowRight') next = index + 1;
    else if (event.key === 'ArrowLeft') next = index - 1;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = all.length - 1;
    else if (grid && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
      const top = all[0]?.offsetTop ?? 0;
      let columns = all.findIndex((other) => other.offsetTop !== top);
      if (columns < 0) columns = all.length;
      next = event.key === 'ArrowDown' ? index + columns : index - columns;
      if (next < 0 || next >= all.length) return; // let the page scroll instead
    } else return;

    next = Math.min(all.length - 1, Math.max(0, next));
    const to = all[next];
    if (!to || to === item) return;
    event.preventDefault();
    // Stay on the same kind of button: card to card, pin to pin.
    const slot = Array.from(item.querySelectorAll('button')).indexOf(target as HTMLButtonElement);
    const controls = to.querySelectorAll('button');
    activate(to);
    (controls[slot] ?? controls[0])?.focus();
  });

  return {
    reset() {
      const all = items();
      all.forEach((item, index) => setTabStop(item, index === 0));
      active = all[0] ?? null;
    },
  };
}

// ---------- page ----------

/**
 * `onLaunch` is called once Roblox is on its way: the app moves to the Play
 * page, which shows the progress. `again` starts the same launch once more.
 */
export function createHome(onLaunch: (again: () => Promise<void>) => void): Page {
  // What the last home_feed said.
  let recent: Game[] = [];
  let pinned: Game[] = [];
  let sorts: GameSort[] = [];
  let feedProblem: string | null = null;
  let pinnedIds = new Set<number>();
  let account: Account | null = null; // null = not signed in
  let friends: Friend[] = [];
  let favorites: Game[] = [];
  let recentSource: 'account' | 'local' = 'local';

  let loaded = false;
  let loading = false;
  let reloadQueued = false; // the account changed while a load was on its way
  let loadedAt = 0;
  let outdated = false; // a game was launched from here, so "Jump back in" has changed

  // Search. An empty query means the feed is showing.
  let query = '';
  let results: Game[] | null = null;
  let searching = false;
  let searchProblem: string | null = null;
  let searchRun = 0; // goes up with every new query, to spot stale replies
  let searchTimer: number | undefined;

  const hintId = uid('home-hint');
  const hint = h('p', { class: 'visually-hidden', id: hintId }, 'Use the arrow keys to move between games.');
  const status = h('p', { class: 'visually-hidden', role: 'status' });

  // ---------- pins ----------

  const isPinned = (universeId: number) => pinnedIds.has(universeId);

  function paintPin(control: HTMLElement, on: boolean): void {
    control.setAttribute('aria-pressed', String(on));
    control.title = on ? 'Unpin from Home' : 'Pin to Home';
  }

  /** `anchor` is the thing the user clicked; it is kept still while the Pinned row above it changes. */
  async function setPinned(game: Game, on: boolean, anchor: Element | null): Promise<void> {
    const list = await api.homePin(
      { universeId: game.universeId, placeId: game.placeId, name: game.name, icon: game.icon },
      on,
    );
    pinned = list;
    pinnedIds = new Set(list.map((entry) => entry.universeId));
    for (const control of el.querySelectorAll<HTMLElement>('.card-pin')) {
      const id = Number(control.closest<HTMLElement>('[data-universe]')?.dataset['universe']);
      paintPin(control, pinnedIds.has(id));
    }
    if (query === '') renderPinned(anchor);
  }

  function pinToggle(game: Game): HTMLButtonElement {
    const control = h(
      'button',
      { type: 'button', class: 'iconbtn card-pin', 'aria-label': `Pin ${game.name} to Home` },
      icon(icons.pin),
    );
    paintPin(control, isPinned(game.universeId));
    let busy = false;
    control.addEventListener('click', () => {
      if (busy) return;
      busy = true;
      setPinned(game, !isPinned(game.universeId), control)
        .catch(store.reportError)
        .finally(() => {
          busy = false;
        });
    });
    return control;
  }

  // ---------- launching and the sheet ----------

  /** `start` is the command that starts Roblox: launch_place, or join_friend. */
  async function startLaunch(start: () => Promise<void>, started?: () => void): Promise<void> {
    await store.flush(); // make sure the last settings change is saved before Roblox reads it
    await start();
    outdated = true;
    started?.();
    onLaunch(start);
  }

  const launchGame = (game: Game, started?: () => void) =>
    startLaunch(() => api.launchPlace(game.placeId), started);

  function playNow(game: Game, control: HTMLButtonElement): void {
    void whileBusy(control, () => launchGame(game).catch(store.reportError));
  }

  function openSheet(game: Game, opener: Element): void {
    const host: SheetHost = {
      isPinned,
      setPinned: (target, on) => setPinned(target, on, opener),
      play: (target, started) => launchGame(target, started),
    };
    openGameSheet(game, host);
  }

  // ---------- cards ----------

  function card(game: Game): HTMLElement {
    const playing = playingText(game);
    const like = likeText(game);
    const open = h(
      'button',
      { type: 'button', class: 'card-open', title: game.name },
      picture(game.icon, 136, 136, 'thumb'),
      h('span', { class: 'card-name' }, game.name),
      playing ? h('span', { class: 'card-meta' }, playing) : null,
      like ? h('span', { class: 'card-meta' }, like) : null,
    );
    open.addEventListener('click', () => openSheet(game, open));
    return h('div', { class: 'card', 'data-item': true, 'data-universe': game.universeId }, open, pinToggle(game));
  }

  /** The wider tile used in the "continue" row: it can start the game straight away. */
  function tile(game: Game): HTMLElement {
    const playing = playingText(game);
    const open = h(
      'button',
      { type: 'button', class: 'tile-open', title: game.name },
      picture(game.icon, 56, 56, 'thumb'),
      h(
        'span',
        { class: 'tile-text' },
        h('span', { class: 'card-name' }, game.name),
        playing ? h('span', { class: 'card-meta' }, playing) : null,
      ),
    );
    open.addEventListener('click', () => openSheet(game, open));

    const play = h(
      'button',
      { type: 'button', class: 'iconbtn play', 'aria-label': `Play ${game.name}`, title: 'Play' },
      icon(icons.launchTriangle),
    );
    play.addEventListener('click', () => playNow(game, play));

    const forget = h(
      'button',
      {
        type: 'button',
        class: 'iconbtn quiet',
        'aria-label': `Remove ${game.name} from Jump back in`,
        title: 'Remove from this list',
      },
      icon(icons.close),
    );
    let busy = false;
    forget.addEventListener('click', () => {
      if (busy) return;
      busy = true;
      api
        .homeForget(game.universeId)
        .then((list) => {
          recent = list;
          if (query === '') renderRecent(true);
        }, store.reportError)
        .finally(() => {
          busy = false;
        });
    });

    return h(
      'div',
      { class: 'tile', 'data-item': true, 'data-universe': game.universeId },
      open,
      // Roblox's own list cannot be edited from here, so it has no remove button.
      h('div', { class: 'tile-actions' }, play, recentSource === 'local' ? forget : null),
    );
  }

  // ---------- friends ----------

  function statusWords(friend: Friend): string {
    if (friend.status === 'in-game') return friend.location ? `In a game: ${friend.location}` : 'In a game';
    if (friend.status === 'in-studio') return friend.location ? `In Studio: ${friend.location}` : 'In Studio';
    return friend.status === 'online' ? 'Online' : 'Offline';
  }

  function friendTile(friend: Friend): HTMLElement {
    const words = statusWords(friend);
    const placeId = friend.status === 'in-game' ? friend.placeId : null;
    let join: HTMLButtonElement | null = null;
    if (placeId !== null) {
      const control = button('Join', () => {
        void whileBusy(control, () =>
          startLaunch(() => api.joinFriend(placeId, friend.serverId)).catch(store.reportError),
        );
      }, 'ghost small');
      control.setAttribute('aria-label', `Join ${friend.displayName}. ${words}`);
      join = control;
    }
    return h(
      'div',
      // Only tiles with a button take part in the row's arrow keys.
      { class: `tile friend ${friend.status}`, 'data-item': join !== null, title: `@${friend.name}` },
      picture(friend.avatar, 44, 44, 'avatar', icons.noAvatar),
      h(
        'span',
        { class: 'tile-text' },
        h('span', { class: 'card-name' }, friend.displayName || friend.name),
        h('span', { class: 'card-meta friend-status', title: words }, h('span', { class: 'dot' }), words),
      ),
      join,
    );
  }

  /** "3 in a game, 2 online" */
  function friendsSummary(): string {
    const playing = friends.filter((friend) => friend.status === 'in-game').length;
    const online = friends.filter((friend) => friend.status === 'online' || friend.status === 'in-studio').length;
    const parts: string[] = [];
    if (playing > 0) parts.push(`${playing} in a game`);
    if (online > 0) parts.push(`${online} online`);
    return parts.length > 0 ? parts.join(', ') : 'Nobody is online right now';
  }

  // ---------- rows ----------

  // Each row's "are the buttons needed, and which end are we at" check.
  const rowChecks = new WeakMap<Element, () => void>();
  let checkQueued = false;

  /** Re-checks every row on the page, once, on the next frame. */
  function checkRows(): void {
    if (checkQueued) return;
    checkQueued = true;
    requestAnimationFrame(() => {
      checkQueued = false;
      for (const scroller of el.querySelectorAll('.scroller')) rowChecks.get(scroller)?.();
    });
  }

  // Rows further down the page are filled in when they come near the screen.
  const waiting = new Map<Element, () => void>();
  let watcher: IntersectionObserver | null = null;

  function fillWhenNear(scroller: HTMLElement, build: () => void): void {
    if (!watcher) {
      watcher = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            watcher?.unobserve(entry.target);
            const pendingBuild = waiting.get(entry.target);
            waiting.delete(entry.target);
            pendingBuild?.();
          }
        },
        { root: el, rootMargin: '240px 0px' },
      );
    }
    waiting.set(scroller, build);
    watcher.observe(scroller);
  }

  function forgetWaitingRows(): void {
    watcher?.disconnect();
    waiting.clear();
  }

  function shelf(
    title: string,
    build: () => HTMLElement[],
    options: { tiles?: boolean; lazy?: boolean; note?: string } = {},
  ): HTMLElement {
    const headingId = uid('shelf');
    const scroller = h('div', {
      class: options.tiles ? 'scroller tiles' : 'scroller',
      role: 'group',
      'aria-labelledby': headingId,
      'aria-describedby': hintId,
    });
    const keys = roving(scroller, false);

    const move = (direction: 1 | -1, control: HTMLElement) => () => {
      if (isUnavailable(control)) return;
      // Almost a full screen of games, keeping one in view to hold your place.
      const distance = Math.max(160, scroller.clientWidth - 160);
      scroller.scrollBy({ left: direction * distance, behavior: reducedMotion.matches ? 'auto' : 'smooth' });
    };
    const back = h(
      'button',
      { type: 'button', class: 'iconbtn', 'aria-label': `Scroll ${title} back`, title: 'Scroll back' },
      icon(icons.chevronLeft),
    );
    const forward = h(
      'button',
      { type: 'button', class: 'iconbtn', 'aria-label': `Scroll ${title} forward`, title: 'Scroll forward' },
      icon(icons.chevronRight),
    );
    back.addEventListener('click', move(-1, back));
    forward.addEventListener('click', move(1, forward));
    const nav = h('div', { class: 'shelf-nav', hidden: true }, back, forward);

    function check(): void {
      const furthest = scroller.scrollWidth - scroller.clientWidth;
      const position = scroller.scrollLeft;
      nav.hidden = furthest <= 1;
      setUnavailable(back, position <= 1);
      setUnavailable(forward, position >= furthest - 1);
    }
    rowChecks.set(scroller, check);

    let queued = false;
    scroller.addEventListener(
      'scroll',
      () => {
        if (queued) return;
        queued = true;
        requestAnimationFrame(() => {
          queued = false;
          check();
        });
      },
      { passive: true },
    );

    const populate = () => {
      scroller.classList.remove('waiting');
      fill(scroller, ...build());
      keys.reset();
      // A row that is built before it is on the page has no width to measure
      // yet, so look again on the next frame.
      checkRows();
    };
    if (options.lazy) {
      scroller.classList.add('waiting');
      fillWhenNear(scroller, populate);
    } else {
      populate();
    }

    return h(
      'section',
      { class: 'shelf' },
      h(
        'header',
        null,
        h(
          'div',
          { class: 'shelf-title' },
          h('h2', { id: headingId }, title),
          options.note ? h('span', { class: 'sub' }, options.note) : null,
        ),
        nav,
      ),
      scroller,
    );
  }

  // ---------- the feed ----------

  const noticeSlot = h('div', null);
  const accountSlot = h('div', null); // the sign-in strip; the signed-in chip lives in the header
  const friendsSlot = h('div', null);
  const recentSlot = h('div', null);
  const favoritesSlot = h('div', null);
  const pinnedSlot = h('div', null);
  const sortsSlot = h('div', null);
  const feedSlots = [noticeSlot, accountSlot, friendsSlot, recentSlot, favoritesSlot, pinnedSlot, sortsSlot];
  const feedEl = h('div', { class: 'feed' }, ...feedSlots);

  function holdShelf(): HTMLElement {
    const cards: HTMLElement[] = [];
    for (let i = 0; i < HOLD_CARDS; i++) {
      cards.push(
        h(
          'div',
          { class: 'card hold' },
          h('span', { class: 'thumb' }),
          h('span', { class: 'hold-bar' }),
          h('span', { class: 'hold-bar short' }),
        ),
      );
    }
    return h(
      'div',
      { class: 'shelf' },
      h('header', null, h('span', { class: 'hold-bar title' })),
      h('div', { class: 'scroller' }, ...cards),
    );
  }

  /** Still boxes the size of the real thing, shown until the first feed arrives. */
  function renderPlaceholders(): void {
    for (const slot of feedSlots) fill(slot);
    const rows: HTMLElement[] = [];
    for (let i = 0; i < HOLD_ROWS; i++) rows.push(holdShelf());
    fill(sortsSlot, h('div', { 'aria-hidden': 'true' }, ...rows));
  }

  // ---------- account ----------

  let signingIn = false; // Roblox's sign-in window has been opened and not answered yet
  let focusSignIn = false; // "Sign out" was just used; its button is about to go away

  const stripText = h('p', { role: 'status' });
  const signInButton = button('Sign in to Roblox', () => {
    signingIn = true;
    paintStrip();
    api.accountSignIn().catch((error: unknown) => {
      signingIn = false;
      paintStrip();
      store.reportError(error);
    });
  });
  const strip = h('div', { class: 'notice home-notice account-strip' }, stripText, signInButton);

  function paintStrip(): void {
    setText(
      stripText,
      signingIn
        ? 'Finish signing in in the Roblox window.'
        : 'Sign in to see your friends, favorites and recently played games.',
    );
    // The window may have been closed or lost behind others; this brings it back.
    setText(signInButton, signingIn ? 'Open the window again' : 'Sign in to Roblox');
  }

  const chipSlot = h('div', { class: 'account-slot', hidden: true });

  /** The signed-in chip in the header. It stays while search results are showing. */
  function renderChip(): void {
    if (account === null) {
      chipSlot.hidden = true;
      fill(chipSlot);
      return;
    }
    const signedIn = account;
    const signOut = button('Sign out', () => {
      void whileBusy(signOut, async () => {
        try {
          focusSignIn = true;
          await api.accountSignOut(); // account-changed follows, and Home reloads
        } catch (error) {
          focusSignIn = false;
          store.reportError(error);
        }
      });
    }, 'ghost small');
    const display = signedIn.displayName || signedIn.name;
    fill(
      chipSlot,
      h(
        'div',
        { class: 'account-chip', title: `Signed in to Roblox as @${signedIn.name}` },
        picture(signedIn.avatar, 28, 28, 'avatar', icons.noAvatar),
        h(
          'span',
          { class: 'account-names' },
          h('span', { class: 'account-name' }, display),
          signedIn.name !== display ? h('span', { class: 'account-handle' }, `@${signedIn.name}`) : null,
        ),
      ),
      signOut,
    );
    chipSlot.hidden = false;
  }

  function renderStrip(): void {
    if (account !== null) {
      fill(accountSlot);
      return;
    }
    paintStrip();
    if (strip.parentNode !== accountSlot) fill(accountSlot, strip);
    if (focusSignIn) {
      focusSignIn = false;
      signInButton.focus();
    }
  }

  function renderFriends(): void {
    if (account === null) {
      fill(friendsSlot);
    } else if (friends.length === 0) {
      fill(
        friendsSlot,
        h(
          'section',
          { class: 'shelf' },
          h('header', null, h('h2', null, 'Friends')),
          h('p', { class: 'sub' }, 'No friends on this account yet. Add some on Roblox and they show up here.'),
        ),
      );
    } else {
      const hidden = friends.length - FRIEND_LIMIT;
      fill(
        friendsSlot,
        shelf(
          'Friends',
          () => [
            ...friends.slice(0, FRIEND_LIMIT).map(friendTile),
            hidden > 0
              ? h('p', { class: 'tile friend more' }, `${plural(hidden, 'more friend is', 'more friends are')} not shown.`)
              : null,
          ].filter((tile): tile is HTMLElement => tile !== null),
          { tiles: true, note: friendsSummary() },
        ),
      );
    }
  }

  function renderNotice(): void {
    if (feedProblem === null) {
      fill(noticeSlot);
      return;
    }
    const retry = button('Try again', () => {
      // The button is replaced by the reload, so put focus back afterwards.
      void load(true).then(() => (noticeSlot.querySelector('button') ?? searchInput).focus());
    });
    fill(noticeSlot, h('div', { class: 'notice home-notice' }, h('p', { role: 'alert' }, feedProblem), retry));
  }

  function renderRecent(keepFocus = false): void {
    const hadFocus = keepFocus && recentSlot.contains(document.activeElement);
    if (recent.length > 0) {
      // Roblox's own list when signed in, otherwise the games started from here.
      const title = recentSource === 'account' ? 'Continue playing' : 'Jump back in';
      fill(recentSlot, shelf(title, () => recent.slice(0, ROW_LIMIT).map(tile), { tiles: true }));
    } else if (sorts.length > 0 && recentSource === 'local') {
      // A first-time user has nothing to jump back into yet.
      fill(recentSlot, h('p', { class: 'sub invite' }, 'Games you launch from here are kept at the top for next time.'));
    } else {
      fill(recentSlot);
    }
    if (hadFocus) (recentSlot.querySelector<HTMLElement>('[data-item] button') ?? searchInput).focus();
  }

  function renderPinned(anchor: Element | null = null): void {
    const hadFocus = pinnedSlot.contains(document.activeElement);
    const before = pinnedSlot.offsetHeight;
    if (pinned.length > 0) {
      fill(pinnedSlot, shelf('Pinned', () => pinned.slice(0, ROW_LIMIT).map(card)));
    } else {
      fill(pinnedSlot);
    }
    // The row grew or shrank above the card that was clicked. Scroll by the
    // same amount so that card stays under the pointer.
    const below =
      anchor !== null &&
      anchor.isConnected &&
      (pinnedSlot.compareDocumentPosition(anchor) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    if (below) el.scrollTop += pinnedSlot.offsetHeight - before;
    if (hadFocus && !pinnedSlot.contains(document.activeElement)) {
      (pinnedSlot.querySelector<HTMLElement>('[data-item] button') ?? searchInput).focus();
    }
  }

  function renderFeed(): void {
    forgetWaitingRows();
    renderNotice();

    renderChip();
    renderStrip();
    renderFriends();
    renderRecent();
    if (favorites.length > 0) {
      fill(favoritesSlot, shelf('Favorites', () => favorites.slice(0, ROW_LIMIT).map(card), { lazy: true }));
    } else {
      fill(favoritesSlot);
    }
    renderPinned();

    fill(
      sortsSlot,
      ...sorts
        .filter((sort) => sort.games.length > 0)
        .map((sort) => shelf(sort.title, () => sort.games.slice(0, ROW_LIMIT).map(card), { lazy: true })),
    );
  }

  /** Takes the feed off the page while search results are showing. */
  function clearFeed(): void {
    forgetWaitingRows();
    for (const slot of feedSlots) fill(slot);
  }

  async function load(refresh: boolean): Promise<void> {
    if (loading) {
      // The answer on its way may be from before the change that asked for this one.
      if (refresh) reloadQueued = true;
      return;
    }
    loading = true;
    setUnavailable(refreshButton, true);
    setText(status, 'Loading games.');
    if (!loaded && query === '') renderPlaceholders();
    try {
      const feed = await api.homeFeed(refresh);
      recent = feed.recent;
      pinned = feed.pinned;
      sorts = feed.sorts;
      feedProblem = feed.error;
      pinnedIds = new Set(feed.pinned.map((game) => game.universeId));
      account = feed.account ?? null;
      friends = feed.friends ?? [];
      favorites = feed.favorites ?? [];
      recentSource = feed.recentSource === 'account' ? 'account' : 'local';
    } catch (error) {
      // Whatever was on the page before stays; only the message is new.
      feedProblem = `Couldn't load games. ${api.errorText(error)}`;
    }
    loaded = true;
    loading = false;
    loadedAt = Date.now();
    outdated = false;
    setUnavailable(refreshButton, false);
    setText(status, feedProblem === null ? 'Games loaded.' : '');
    if (query === '') renderFeed();
    else renderChip();
    if (reloadQueued) {
      reloadQueued = false;
      await load(true);
    }
  }

  // Signing in or out happens in the backend (and in Roblox's own window).
  // Either way the feed is different now.
  void api.onAccountChanged(() => {
    signingIn = false;
    void load(true);
  });

  // ---------- search ----------

  const searchInput = h('input', {
    type: 'search',
    class: 'input',
    placeholder: 'Search Roblox games',
    'aria-label': 'Search Roblox games',
    spellcheck: 'false',
    autocomplete: 'off',
    enterkeyhint: 'search',
    maxlength: '80',
  });
  const clearButton = h(
    'button',
    { type: 'button', class: 'search-clear', 'aria-label': 'Clear search', title: 'Clear search', hidden: true },
    icon(icons.close),
  );
  const searchBox = h('div', { class: 'searchbox', role: 'search' }, icon(icons.search), searchInput, clearButton);

  const resultsTitleId = uid('results');
  const resultsTitle = h('h2', { id: resultsTitleId });
  const resultsNote = h('p', { class: 'sub', role: 'status' });
  const resultsGrid = h('div', {
    class: 'results',
    role: 'group',
    'aria-labelledby': resultsTitleId,
    'aria-describedby': hintId,
  });
  const resultsKeys = roving(resultsGrid, true);
  const resultsMessage = h('div', null);
  const resultsEl = h(
    'section',
    { class: 'shelf results-view', hidden: true },
    h('header', null, resultsTitle, resultsNote),
    resultsGrid,
    resultsMessage,
  );

  function renderResultsHead(): void {
    setText(resultsTitle, `Results for "${query}"`);
    if (searching) setText(resultsNote, 'Searching.');
    else if (results && results.length > 0) setText(resultsNote, plural(results.length, 'game', 'games'));
    else setText(resultsNote, '');
  }

  function renderResults(): void {
    renderResultsHead();
    const list = results ?? [];
    fill(resultsGrid, ...list.map(card));
    resultsKeys.reset();
    resultsGrid.hidden = list.length === 0;

    if (searchProblem !== null) {
      const retry = button('Try again', () => {
        void runSearch().then(() => (resultsMessage.querySelector('button') ?? searchInput).focus());
      });
      fill(
        resultsMessage,
        h('div', { class: 'notice home-notice' }, h('p', { role: 'alert' }, `Couldn't search. ${searchProblem}`), retry),
      );
    } else if (results !== null && results.length === 0) {
      fill(
        resultsMessage,
        h('p', { class: 'sub invite' }, `No games match "${query}". Check the spelling, or try fewer words.`),
      );
    } else {
      fill(resultsMessage);
    }
  }

  async function runSearch(): Promise<void> {
    window.clearTimeout(searchTimer);
    if (query === '') return;
    const run = ++searchRun;
    const asked = query;
    searching = true;
    renderResultsHead();
    try {
      const list = await api.homeSearch(asked);
      if (run !== searchRun) return; // the query has changed since; a newer reply is coming
      results = list.slice(0, RESULT_LIMIT);
      searchProblem = null;
    } catch (error) {
      if (run !== searchRun) return;
      results = null;
      searchProblem = api.errorText(error);
    }
    searching = false;
    renderResults();
  }

  function queryChanged(): void {
    clearButton.hidden = searchInput.value === '';
    const next = searchInput.value.trim();
    if (next === query) return;
    const wasFeed = query === '';
    query = next;
    searchRun += 1; // anything still on its way is for an older query
    window.clearTimeout(searchTimer);

    if (query === '') {
      // Back to the feed.
      searching = false;
      results = null;
      searchProblem = null;
      resultsEl.hidden = true;
      fill(resultsGrid);
      fill(resultsMessage);
      feedEl.hidden = false;
      if (loaded) renderFeed();
      else if (loading) renderPlaceholders();
      el.scrollTop = 0;
      return;
    }

    if (wasFeed) {
      clearFeed();
      feedEl.hidden = true;
      resultsEl.hidden = false;
      el.scrollTop = 0;
    }
    searching = true;
    renderResultsHead();
    searchTimer = window.setTimeout(() => void runSearch(), SEARCH_DELAY);
  }

  function clearSearch(): void {
    searchInput.value = '';
    queryChanged();
    searchInput.focus();
  }

  searchInput.addEventListener('input', queryChanged);
  searchInput.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      queryChanged();
      void runSearch();
    } else if (event.key === 'Escape' && searchInput.value !== '') {
      event.preventDefault();
      clearSearch();
    }
  });
  clearButton.addEventListener('click', clearSearch);

  // ---------- frame ----------

  const refreshButton = h(
    'button',
    { type: 'button', class: 'ghost withicon', title: 'Load the game lists again' },
    icon(icons.refresh),
    'Refresh',
  );
  refreshButton.addEventListener('click', () => {
    if (!isUnavailable(refreshButton)) void load(true);
  });

  const el = h(
    'section',
    { class: 'page', id: 'home' },
    h('div', { class: 'homebar' }, h('h1', null, 'Home'), searchBox, chipSlot, refreshButton),
    hint,
    status,
    feedEl,
    resultsEl,
  );

  // Row buttons depend on how wide the page is.
  new ResizeObserver(checkRows).observe(el);

  return {
    el,
    sync() {
      // Nothing on Home depends on the settings.
    },
    shown() {
      if (!loaded || outdated || Date.now() - loadedAt > RELOAD_AFTER) void load(false);
    },
  };
}
