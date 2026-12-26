import type { Theme } from './prefs';

/** 'auto' lets the stylesheet follow the system without a script listener. */
export function applyTheme(theme: Theme): void {
  const root = document.documentElement;
  if (theme === 'auto') {
    root.removeAttribute('data-theme');
  } else {
    root.setAttribute('data-theme', theme);
  }
}
