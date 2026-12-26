/** Behind this many seconds it jumps to the newest picture; behind less it only plays faster. */
const JUMP_BEHIND = 0.6;
const HURRY_BEHIND = 0.15;
const KEEP_BEHIND = 0.04;
/** Pictures played this many seconds ago may be freed. */
const KEEP_PLAYED = 5;

/** Plays fragments from the worker in a <video>, for pages where WebCodecs is not allowed. */
export class MsePlayer {
  private source: MediaSource | null = null;
  private buffer: SourceBuffer | null = null;
  private url = '';
  private queue: Uint8Array<ArrayBuffer>[] = [];
  /** Time of the newest picture. */
  private edge = 0;
  /** Times of the IDRs that are still in the buffer. */
  private keys: number[] = [];
  private shown = 0;
  private shownAt = performance.now();

  constructor(
    private readonly video: HTMLVideoElement,
    onPicture: () => void,
    private readonly onFailure: () => void,
  ) {
    video.addEventListener('loadeddata', onPicture);
    video.addEventListener('error', () => {
      if (this.source) this.fail();
    });
  }

  /** `codec` comes with the first fragment of a new stream. */
  push(data: Uint8Array<ArrayBuffer>, time: number, key = false, codec?: string): void {
    if (codec) this.open(codec);
    if (!this.source) return;
    this.queue.push(data);
    this.edge = time;
    if (key) this.keys.push(time);
    this.pump();
  }

  close(): void {
    this.source = null;
    this.buffer = null;
    this.queue = [];
    this.keys = [];
    if (!this.url) return;
    URL.revokeObjectURL(this.url);
    this.url = '';
    this.video.removeAttribute('src');
    this.video.load();
  }

  /** Pictures per second since the last call. */
  fps(): number {
    const { totalVideoFrames, droppedVideoFrames } = this.video.getVideoPlaybackQuality();
    const [shown, now] = [totalVideoFrames - droppedVideoFrames, performance.now()];
    const fps = Math.round((Math.max(0, shown - this.shown) * 1000) / (now - this.shownAt));
    [this.shown, this.shownAt] = [shown, now];
    return fps;
  }

  private open(codec: string): void {
    this.close();
    const source = new MediaSource();
    this.source = source;
    source.addEventListener('sourceopen', () => {
      if (this.source !== source || this.buffer) return;
      try {
        this.buffer = source.addSourceBuffer(`video/mp4; codecs="${codec}"`);
      } catch {
        this.fail();
        return;
      }
      this.buffer.addEventListener('updateend', () => {
        if (this.source !== source) return;
        this.follow();
        this.trim();
        this.pump();
      });
      this.pump();
    });
    this.url = URL.createObjectURL(source);
    this.video.src = this.url;
    // Refused only until the page is visible or touched; `follow` asks again.
    this.video.play().catch(() => {});
  }

  private pump(): void {
    if (!this.buffer || this.buffer.updating || !this.queue.length) return;
    const data = this.queue.shift()!;
    try {
      this.buffer.appendBuffer(data);
    } catch {
      this.fail();
    }
  }

  /** Frees what was played, or a page that stays open for hours fills the memory. */
  private trim(): void {
    const { buffer, keys, video } = this;
    const played = keys.filter((time) => time < video.currentTime - KEEP_PLAYED);
    // The last of them is needed by the pictures after it, so the buffer then begins there.
    if (!buffer || buffer.updating || played.length < 2) return;
    this.keys = keys.slice(played.length - 1);
    // The browser goes on to the next IDR after this end, which is that one.
    buffer.remove(0, this.keys[0] - 0.001);
  }

  /** Stays close to the newest picture. */
  private follow(): void {
    const { video, edge } = this;
    if (video.paused) video.play().catch(() => {});
    const behind = edge - video.currentTime;
    if (behind > JUMP_BEHIND || behind < -0.5) {
      video.currentTime = Math.max(0, edge - KEEP_BEHIND);
      video.playbackRate = 1;
    } else {
      const rate = behind > HURRY_BEHIND ? 1.1 : behind < KEEP_BEHIND / 2 ? 0.95 : 1;
      if (video.playbackRate !== rate) video.playbackRate = rate;
    }
  }

  private fail(): void {
    this.close();
    this.onFailure();
  }
}
