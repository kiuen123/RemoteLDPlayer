import type { InputState } from './input-state';

const FINGER = -3; // -1 and -2 are the fingers of Pinch
/** How far one notch moves the finger, as a share of the picture. */
const PER_NOTCH = 0.12;
/** Android would take a shorter way for a tap. */
const SHORTEST = 0.05;
/** The finger stays this far from the edge, where Android has gestures of its own. */
const EDGE = 0.08;
/** The room the finger has at least when it is put down. */
const ROOM = 0.4;
/** Share of the remaining way that the finger goes in each frame. */
const EASE = 0.3;
const ARRIVED = 0.002;
/** The finger rests this long before it lifts, or Android would take it for a fling. */
const REST_MS = 150;

const within = (low: number, n: number, high: number) => Math.min(high, Math.max(low, n));
const inside = (n: number) => within(EDGE, n, 1 - EDGE);
/** Where to put the finger down so that it can go `by` from about `n`. */
const start = (n: number, by: number) =>
  within(by < 0 ? ROOM : EDGE, n, by > 0 ? 1 - ROOM : 1 - EDGE);

/** Turns the wheel into a finger that drags the page, since Android knows no wheel here. */
export class Wheel {
  private at = { x: 0, y: 0 };
  private target = { x: 0, y: 0 };
  /** Movement that is still too short to put the finger down for. */
  private waiting = { x: 0, y: 0 };
  private gliding = false;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly input: InputState,
    private readonly nextFrame: (callback: () => void) => void,
  ) {}

  /** `dx` and `dy` as in the protocol: 120 is one notch, positive is right and up. */
  scroll(x: number, y: number, dx: number, dy: number): void {
    // Together with another finger it would be a pinch.
    if (this.input.othersDown(FINGER)) return;
    const by = { x: (-dx / 120) * PER_NOTCH, y: (dy / 120) * PER_NOTCH };
    if (this.input.isDown(FINGER)) {
      const next = { x: inside(this.target.x + by.x), y: inside(this.target.y + by.y) };
      const stuck = next.x === this.at.x && next.y === this.at.y && !this.gliding;
      this.target = next;
      if (!stuck) return this.go();
      this.end(); // the finger is as far as it goes: take hold again
    }
    this.waiting = { x: this.waiting.x + by.x, y: this.waiting.y + by.y };
    if (Math.hypot(this.waiting.x, this.waiting.y) < SHORTEST) {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.end(), REST_MS);
      return;
    }
    this.at = { x: start(x, this.waiting.x), y: start(y, this.waiting.y) };
    this.target = { x: inside(this.at.x + this.waiting.x), y: inside(this.at.y + this.waiting.y) };
    this.waiting = { x: 0, y: 0 };
    this.input.down(FINGER, this.at.x, this.at.y);
    this.go();
  }

  /** Lifts the finger at once, for example because a real one comes. */
  end(): void {
    clearTimeout(this.timer);
    this.waiting = { x: 0, y: 0 };
    // Does nothing if it was released meanwhile.
    this.input.up(FINGER, this.at.x, this.at.y);
  }

  private go(): void {
    clearTimeout(this.timer);
    if (this.gliding) return;
    this.gliding = true;
    this.nextFrame(() => this.glide());
  }

  private glide(): void {
    this.gliding = false;
    // Something else may have released everything.
    if (!this.input.isDown(FINGER)) return;
    const left = { x: this.target.x - this.at.x, y: this.target.y - this.at.y };
    const arrived = Math.hypot(left.x, left.y) < ARRIVED;
    this.at = arrived
      ? { ...this.target }
      : { x: this.at.x + left.x * EASE, y: this.at.y + left.y * EASE };
    this.input.move(FINGER, this.at.x, this.at.y);
    if (arrived) this.timer = setTimeout(() => this.end(), REST_MS);
    else this.go();
  }
}
