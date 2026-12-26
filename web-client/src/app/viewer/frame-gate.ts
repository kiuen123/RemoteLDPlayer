/** About 130 ms of video at 30 fps. Beyond this the picture is late enough to start over at an IDR. */
export const MAX_DECODE_QUEUE = 4;

/** The server sends at most one requested IDR every 2 seconds. */
const KEYFRAME_RETRY_MS = 2000;

export interface GateDecision {
  decode: boolean;
  /** Empty the decoder first: this IDR replaces everything still waiting in it. */
  reset: boolean;
  requestKeyframe: boolean;
}

/** Decides which frames reach the decoder. A P-frame never follows a gap. */
export class FrameGate {
  private waiting = true;
  private lastRequest = -Infinity;

  /** Call after a new Config or a decoder error. */
  needKey(): void {
    this.waiting = true;
  }

  accept(isKey: boolean, queueSize: number, nowMs: number): GateDecision {
    const behind = queueSize > MAX_DECODE_QUEUE;
    if (isKey) {
      this.waiting = false;
      return { decode: true, reset: behind, requestKeyframe: false };
    }
    if (behind) this.waiting = true;
    if (!this.waiting) return { decode: true, reset: false, requestKeyframe: false };

    return { decode: false, reset: false, requestKeyframe: this.requestDue(nowMs) };
  }

  /** True when a KeyframeRequest may go out now; counts it as sent. */
  requestDue(nowMs: number): boolean {
    if (nowMs - this.lastRequest < KEYFRAME_RETRY_MS) return false;
    this.lastRequest = nowMs;
    return true;
  }
}
