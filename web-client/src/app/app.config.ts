import { provideHttpClient, withInterceptors } from '@angular/common/http';
import { type ApplicationConfig, provideBrowserGlobalErrorListeners } from '@angular/core';
import {
  type NavigationError,
  provideRouter,
  withComponentInputBinding,
  withNavigationErrorHandler,
} from '@angular/router';
import { routes } from './app.routes';
import { expiredSession } from './core/auth';

const STALE_CHUNK =
  /Failed to fetch dynamically imported module|error loading dynamically imported module|Importing a module script failed|is not a valid JavaScript MIME type/i;
const RELOAD_KEY = 'ldr-chunk-reload';
const RELOAD_GAP_MS = 10_000;

/** Loads the target page anew when its chunk is gone because the app was built again. */
async function reloadOnStaleChunk({ error, url }: NavigationError): Promise<void> {
  const message = error instanceof Error ? error.message : String(error);
  if (!STALE_CHUNK.test(message)) return;
  try {
    // The error is the same while the host is off. Then the app that is open is worth more.
    const { ok } = await fetch(url, { method: 'HEAD', cache: 'no-store' });
    if (!ok || Date.now() - Number(sessionStorage.getItem(RELOAD_KEY)) < RELOAD_GAP_MS) return;
    sessionStorage.setItem(RELOAD_KEY, String(Date.now()));
  } catch {
    return;
  }
  location.assign(url);
}

export const appConfig: ApplicationConfig = {
  providers: [
    provideBrowserGlobalErrorListeners(),
    provideHttpClient(withInterceptors([expiredSession])),
    provideRouter(
      routes,
      withComponentInputBinding(),
      withNavigationErrorHandler((failed) => void reloadOnStaleChunk(failed)),
    ),
  ],
};
