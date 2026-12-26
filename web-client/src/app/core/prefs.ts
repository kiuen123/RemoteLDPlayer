export type Theme = 'auto' | 'light' | 'dark';

/** Choices kept in this browser only. */
export interface Prefs {
  theme: Theme;
  decoder: 'cpu' | 'gpu';
  /** Preset of the wire protocol for newly opened instances: 0 saver, 1 standard, 2 smooth, 3 FHD 30, 4 FHD 60. */
  preset: number;
  /** Machines per row on the dashboard: 0 automatic, else 1 to 10. */
  columns: number;
  /** Names of collapsed groups on the dashboard. */
  closedGroups: string[];
}

const KEY = 'ldr-prefs';

export function loadPrefs(): Prefs {
  let saved: Partial<Prefs> | null = null;
  try {
    saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
  } catch {
    // Unreadable or blocked storage means the defaults.
  }
  const columns =
    typeof saved?.columns === 'number' &&
    Number.isInteger(saved.columns) &&
    saved.columns >= 1 &&
    saved.columns <= 10
      ? saved.columns
      : 0;
  const closedGroups = Array.isArray(saved?.closedGroups)
    ? saved.closedGroups.filter((name): name is string => typeof name === 'string')
    : [];
  return {
    theme: saved?.theme === 'light' || saved?.theme === 'dark' ? saved.theme : 'auto',
    decoder: saved?.decoder === 'gpu' ? 'gpu' : 'cpu',
    preset: [0, 1, 2, 3, 4].find((p) => p === saved?.preset) ?? 1,
    columns,
    closedGroups,
  };
}

/** False when the browser does not let pages store anything. */
export function savePrefs(prefs: Prefs): boolean {
  try {
    localStorage.setItem(KEY, JSON.stringify(prefs));
    return true;
  } catch {
    return false;
  }
}
