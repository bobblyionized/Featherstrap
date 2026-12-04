// Every icon in the app, hand-drawn in the mockup's stroke style.
// These are fixed strings; nothing dynamic is ever interpolated into them.

const stroke20 = 'viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7"';
const stroke26 =
  'viewBox="0 0 26 26" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"';

/** The small feather used as the app mark. */
export const mark =
  '<svg class="mark" viewBox="0 0 30 30" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
  '<path d="M5 25 C10 18 15 13 25 5"/>' +
  '<path d="M25 5 C17 4 9 9 8 19 C17 20 24 14 25 5 Z"/>' +
  '<path d="M12 17 L18 15 M14 13.5 L20 11"/></svg>';

// ---------- rail ----------

export const railHome =
  `<svg ${stroke20} stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 9.4 L10 3.4 L16.6 9.4 V16.4 H12.2 V11.8 H7.8 V16.4 H3.4 Z"/></svg>`;

export const railPlay =`<svg ${stroke20} stroke-linejoin="round"><path d="M6 3.8 L15.5 10 L6 16.2 Z"/></svg>`;

export const railPerformance =
  `<svg ${stroke20} stroke-linecap="round"><path d="M3.2 14.5 A7.3 7.3 0 1 1 16.8 14.5"/>` +
  '<path d="M10 11.5 L13.6 6.6"/><circle cx="10" cy="11.8" r="1.3" fill="currentColor" stroke="none"/></svg>';

export const railFlags =
  `<svg ${stroke20} stroke-linecap="round" stroke-linejoin="round"><path d="M5 17.5 V3"/>` +
  '<path d="M5 3.8 C8 2.2 10 5.4 15.5 3.8 V11 C10 12.6 8 9.4 5 11"/></svg>';

export const railMods =
  `<svg ${stroke20} stroke-linejoin="round"><rect x="3" y="3" width="6" height="6" rx="1.4"/>` +
  '<rect x="11" y="11" width="6" height="6" rx="1.4"/><path d="M14 3 L17 6 L14 9 L11 6 Z"/>' +
  '<rect x="3" y="11" width="6" height="6" rx="1.4"/></svg>';

export const railSettings =
  `<svg ${stroke20} stroke-linecap="round"><path d="M3 6 H17 M3 14 H17"/>` +
  '<circle cx="7.5" cy="6" r="2.2" fill="#0a101c"/><circle cx="12.5" cy="14" r="2.2" fill="#0a101c"/></svg>';

// ---------- title bar ----------

export const minimize =
  '<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M2 6.5 H10"/></svg>';

export const close =
  '<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M2.5 2.5 L9.5 9.5 M9.5 2.5 L2.5 9.5"/></svg>';

// ---------- Play ----------

export const launchTriangle =
  '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M4 2.4 L13.2 8 L4 13.6 Z"/></svg>';

// ---------- Home ----------

const round20 = `${stroke20} stroke-linecap="round" stroke-linejoin="round"`;

export const search = `<svg ${round20}><circle cx="8.8" cy="8.8" r="5.3"/><path d="M12.8 12.8 L16.6 16.6"/></svg>`;

/** Most of a circle, with a corner at its open end. */
export const refresh =
  `<svg ${round20}><path d="M16 10 A6 6 0 1 1 13.86 5.4"/><path d="M14.4 2.4 V5.8 H11"/></svg>`;

export const chevronLeft = `<svg ${round20}><path d="M12 4.5 L6.5 10 L12 15.5"/></svg>`;

export const chevronRight = `<svg ${round20}><path d="M8 4.5 L13.5 10 L8 15.5"/></svg>`;

/** A push pin. The head is filled in by CSS while the game is pinned. */
export const pin =
  `<svg ${round20}><path class="pin-head" d="M7.2 3.2 H12.8 L12.1 8.2 L14.6 11.4 H5.4 L7.9 8.2 Z"/><path d="M10 11.4 V17"/></svg>`;

/** A toy brick, shown where a game has no picture. */
export const noPicture =
  '<svg class="no-picture" viewBox="0 0 40 40" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round">' +
  '<rect x="7" y="14" width="26" height="17" rx="2.5"/><path d="M12.5 14 V10 H17.5 V14 M22.5 14 V10 H27.5 V14"/></svg>';

/** A head and shoulders, shown where a person has no picture. */
export const noAvatar =
  '<svg class="no-picture" viewBox="0 0 40 40" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
  '<circle cx="20" cy="15" r="6"/><path d="M8.5 33 C9.5 26 14 23.5 20 23.5 C26 23.5 30.5 26 31.5 33"/></svg>';

// ---------- Mods ----------

/** The ordinary arrow pointer, for the "Roblox's own cursor" tile. */
export const cursorArrow =
  '<svg viewBox="0 0 40 40" fill="#fff" stroke="#0d1422" stroke-width="2" stroke-linejoin="round">' +
  '<path d="M11 6 V30 L17.2 24.4 L21.4 34 L25.6 32.2 L21.4 22.8 H29.6 Z"/></svg>';

// ---------- presets ----------

export const presetMaximum =
  `<svg ${stroke26}><path d="M8 22 C12 17 15 13 23 5"/><path d="M23 5 C17 4 11 8 10 16 C17 17 22 12 23 5 Z"/>` +
  '<path d="M3 9 H8 M2 13.5 H6.5 M3 18 H6"/></svg>';

export const presetFeatherweight =
  `<svg ${stroke26}><path d="M4 22 C9 16 13 12 22 4"/><path d="M22 4 C15 3 8 7.5 7 16.5 C15 17.5 21 12 22 4 Z"/></svg>`;

export const presetBalanced =
  `<svg ${stroke26}><path d="M13 4 V22 M5 8 H21"/>` +
  '<path d="M5 8 L2.5 15 A3 3 0 0 0 7.5 15 Z M21 8 L18.5 15 A3 3 0 0 0 23.5 15 Z"/></svg>';

export const presetOff =
  `<svg ${stroke26}><circle cx="13" cy="13" r="9"/><path d="M6.8 19.2 L19.2 6.8"/></svg>`;
