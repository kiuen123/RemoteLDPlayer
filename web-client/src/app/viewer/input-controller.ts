import type { InputState } from './input-state';
import { type Size, toPicture, wheelNotches } from './geometry';
import { Pinch } from './pinch';
import { SCANCODES } from './scancodes';
import { Wheel } from './wheel';

export interface InputHooks {
  /** True while connected, for a user who may operate the instance. */
  active(): boolean;
  picture(): Size;
  text(text: string): void;
  /** Ctrl+Alt+Q: the way out of the picture for keyboard users. */
  leave(): void;
  /** Ctrl+Alt+PageUp/PageDown/Digit1..9: switch between openable instance tabs. */
  switchTo(where: 'previous' | 'next' | number): void;
}

/** Wires DOM events on `stage` to `input`. Kept outside Angular so moves cause no change detection. */
export function attachInput(
  stage: HTMLElement,
  input: InputState,
  hooks: InputHooks,
  signal: AbortSignal,
): void {
  const at = (e: MouseEvent) =>
    toPicture(e.clientX, e.clientY, stage.getBoundingClientRect(), hooks.picture());
  const on = <K extends keyof HTMLElementEventMap>(
    type: K,
    handler: (event: HTMLElementEventMap[K]) => void,
  ) => stage.addEventListener(type, handler, { signal, passive: false });

  const nextFrame = (callback: () => void) => void requestAnimationFrame(callback);
  const pinch = new Pinch(input, nextFrame);
  const wheel = new Wheel(input, nextFrame);
  on('pointerdown', (e) => {
    if (!hooks.active()) return;
    stage.focus({ preventScroll: true });
    if (e.button !== 0) return;
    const p = at(e);
    if (!p?.inside) return;
    e.preventDefault();
    stage.setPointerCapture(e.pointerId);
    wheel.end();
    input.down(e.pointerId, p.x, p.y);
  });
  on('pointermove', (e) => {
    const p = at(e);
    if (!p) return;
    // While another mouse button stays down, releasing the left one arrives as a move.
    if (e.pointerType === 'mouse' && !(e.buttons & 1)) input.up(e.pointerId, p.x, p.y);
    else input.move(e.pointerId, p.x, p.y);
  });
  on('pointerup', (e) => {
    const p = at(e);
    if (p) input.up(e.pointerId, p.x, p.y);
  });
  on('pointercancel', (e) => input.cancel(e.pointerId));
  on('lostpointercapture', (e) => input.cancel(e.pointerId));
  on('contextmenu', (e) => {
    if (hooks.active()) e.preventDefault();
  });
  on('wheel', (e) => {
    const p = hooks.active() ? at(e) : null;
    if (!p?.inside) return;
    e.preventDefault();
    // Browsers count down as positive, the protocol counts up as positive.
    const dy = -wheelNotches(e.deltaY, e.deltaMode);
    if (e.ctrlKey) {
      wheel.end();
      pinch.zoom(p.x, p.y, dy);
    } else wheel.scroll(p.x, p.y, wheelNotches(e.deltaX, e.deltaMode), dy);
  });

  on('keydown', (e) => {
    if (e.ctrlKey && e.altKey) {
      const where =
        e.code === 'PageUp'
          ? 'previous'
          : e.code === 'PageDown'
            ? 'next'
            : /^Digit[1-9]$/.test(e.code)
              ? Number(e.code.slice(5))
              : null;
      if (where !== null) {
        e.preventDefault();
        input.releaseAll();
        hooks.switchTo(where);
        return;
      }
    }
    if (!hooks.active()) return;
    if (e.ctrlKey && e.altKey && e.code === 'KeyQ') {
      e.preventDefault();
      input.releaseAll();
      hooks.leave();
      return;
    }
    // Let the browser fire `paste`, which sends the clipboard as text.
    const pasting = (e.ctrlKey && e.code === 'KeyV') || (e.shiftKey && e.code === 'Insert');
    if (pasting || e.code.startsWith('Meta')) return;
    const scancode = SCANCODES[e.code];
    if (scancode) {
      e.preventDefault();
      input.key(scancode, true);
    } else if (!e.code && [...e.key].length === 1) {
      // Vietnamese typing tools such as UniKey inject finished characters without a key code.
      e.preventDefault();
      hooks.text(e.key);
    }
  });
  on('keyup', (e) => {
    const scancode = SCANCODES[e.code];
    if (scancode) input.key(scancode, false);
  });
  on('paste', (e) => {
    const text = e.clipboardData?.getData('text/plain');
    if (!hooks.active() || !text) return;
    e.preventDefault();
    input.releaseAll(); // Ctrl is down and would turn the text into shortcuts
    hooks.text(text);
  });

  const release = () => input.releaseAll();
  on('blur', release);
  window.addEventListener('blur', release, { signal });
  window.addEventListener('pagehide', release, { signal });
  document.addEventListener('visibilitychange', release, { signal });
}
