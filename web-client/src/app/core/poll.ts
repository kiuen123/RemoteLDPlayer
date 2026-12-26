import { DestroyRef, inject } from '@angular/core';

/**
 * Runs `task` now and again `ms` after each run ends, only while the tab is visible.
 * Returns a function that runs it at once. Call in an injection context.
 */
export function pollWhileVisible(task: () => Promise<void>, ms: number): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running = false;
  let again = false;
  let stopped = false;

  const run = async () => {
    clearTimeout(timer);
    if (stopped || document.hidden) return;
    if (running) {
      again = true;
      return;
    }
    running = true;
    await task();
    running = false;
    timer = setTimeout(run, again ? 0 : ms);
    again = false;
  };

  document.addEventListener('visibilitychange', run);
  inject(DestroyRef).onDestroy(() => {
    stopped = true;
    clearTimeout(timer);
    document.removeEventListener('visibilitychange', run);
  });
  void run();
  return () => void run();
}
