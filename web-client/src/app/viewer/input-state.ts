import type { Uplink } from '../core/protocol/codec';

const FULL_PRESSURE = 65535;

interface Pointer {
  slot: number;
  x: number;
  y: number;
  moved: boolean;
}

/** Tracks what is held down, and sends at most one move per pointer per animation frame. */
export class InputState {
  private readonly pointers = new Map<number, Pointer>();
  private readonly keys = new Set<number>();
  private scheduled = false;

  constructor(
    private readonly send: (message: Uplink) => void,
    private readonly nextFrame: (callback: () => void) => void,
  ) {}

  isDown(id: number): boolean {
    return this.pointers.has(id);
  }

  othersDown(id: number): boolean {
    return this.pointers.size > (this.pointers.has(id) ? 1 : 0);
  }

  down(id: number, x: number, y: number): void {
    if (this.pointers.has(id)) return;
    const used = new Set([...this.pointers.values()].map((p) => p.slot));
    let slot = 0;
    while (used.has(slot)) slot++;
    this.pointers.set(id, { slot, x, y, moved: false });
    this.touch(0, slot, x, y);
  }

  move(id: number, x: number, y: number): void {
    const p = this.pointers.get(id);
    if (!p) return;
    p.x = x;
    p.y = y;
    p.moved = true;
    this.schedule();
  }

  up(id: number, x: number, y: number): void {
    const p = this.pointers.get(id);
    if (!p) return;
    this.pointers.delete(id);
    this.touch(2, p.slot, x, y);
  }

  cancel(id: number): void {
    const p = this.pointers.get(id);
    if (!p) return;
    this.pointers.delete(id);
    this.touch(3, p.slot, p.x, p.y);
  }

  /** Repeated downs go through, as they do from a real keyboard. */
  key(scancode: number, isDown: boolean): void {
    if (isDown) this.keys.add(scancode);
    else if (!this.keys.delete(scancode)) return;
    this.send({ type: 'key', act: isDown ? 0 : 1, scancode });
  }

  releaseAll(): void {
    for (const id of [...this.pointers.keys()]) this.cancel(id);
    for (const scancode of [...this.keys]) this.key(scancode, false);
  }

  private touch(act: 0 | 1 | 2 | 3, slot: number, x: number, y: number): void {
    const pressure = act < 2 ? FULL_PRESSURE : 0;
    this.send({ type: 'touch', act, pointer_id: slot, x, y, pressure });
  }

  private schedule(): void {
    if (this.scheduled) return;
    this.scheduled = true;
    this.nextFrame(() => this.flush());
  }

  private flush(): void {
    this.scheduled = false;
    for (const p of this.pointers.values()) {
      if (p.moved) this.touch(1, p.slot, p.x, p.y);
      p.moved = false;
    }
  }
}
