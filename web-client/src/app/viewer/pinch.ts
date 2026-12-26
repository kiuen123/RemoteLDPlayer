import type { InputState } from './input-state';

/** Distance of each finger from the middle, as a share of the picture's width. */
const NEAR = 0.15; // Android ignores a pinch that starts with the fingers closer together
const FAR = 0.4;
const PER_NOTCH = 1.15;
/** Share of the remaining way that the fingers go in each frame. */
const EASE = 0.25;
const ARRIVED = 0.002;
/** The fingers rest this long before they lift, or Android would take it for a fling. */
const REST_MS = 150;
const LEFT = -1;
const RIGHT = -2;

/**
 * Turns Ctrl + wheel, which is also what a touchpad pinch sends, into two fingers. They glide,
 * because fingers that jump look infinitely fast and throw the picture away.
 */
export class Pinch {
  private x = 0;
  private y = 0;
  private distance = NEAR;
  private target = NEAR;
  private gliding = false;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly input: InputState,
    private readonly nextFrame: (callback: () => void) => void,
  ) {}

  /** `dy` as in the protocol: 120 is one notch, and up zooms in. */
  zoom(x: number, y: number, dy: number): void {
    if (dy === 0) return;
    // The fingers are as far as they go: lift them and take hold again.
    if (this.input.isDown(LEFT) && this.distance === (dy > 0 ? FAR : NEAR)) this.end();
    if (!this.input.isDown(LEFT)) {
      this.x = Math.min(1 - FAR, Math.max(FAR, x));
      this.y = y;
      this.distance = this.target = dy > 0 ? NEAR : FAR;
      this.input.down(LEFT, this.x - this.distance, y);
      this.input.down(RIGHT, this.x + this.distance, y);
    }
    const next = this.target * PER_NOTCH ** (dy / 120);
    this.target = Math.min(FAR, Math.max(NEAR, next));
    clearTimeout(this.timer);
    if (!this.gliding) {
      this.gliding = true;
      this.nextFrame(() => this.glide());
    }
  }

  private glide(): void {
    // Something else may have released everything.
    if (!this.input.isDown(LEFT)) {
      this.gliding = false;
      return;
    }
    const left = this.target - this.distance;
    const arrived = Math.abs(left) < ARRIVED;
    this.distance = arrived ? this.target : this.distance + left * EASE;
    this.input.move(LEFT, this.x - this.distance, this.y);
    this.input.move(RIGHT, this.x + this.distance, this.y);
    if (arrived) {
      this.gliding = false;
      this.timer = setTimeout(() => this.end(), REST_MS);
    } else {
      this.nextFrame(() => this.glide());
    }
  }

  private end(): void {
    clearTimeout(this.timer);
    // Does nothing for fingers that were released meanwhile.
    this.input.up(LEFT, this.x - this.distance, this.y);
    this.input.up(RIGHT, this.x + this.distance, this.y);
  }
}
