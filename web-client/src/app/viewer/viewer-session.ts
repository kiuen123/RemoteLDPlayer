import { DestroyRef, Injectable, computed, inject, signal } from '@angular/core';
import { HttpErrorResponse } from '@angular/common/http';
import { Api } from '../core/api';
import { codeText, errorCode, errorText } from '../core/messages';
import {
  Code,
  PROTOCOL_VERSION,
  type StatsMessage,
  type Uplink,
  encodeUplink,
  splitText,
} from '../core/protocol/codec';
import { loadPrefs } from '../core/prefs';
import type { Size } from './geometry';
import { MsePlayer } from './mse-player';
import type { FromWorker, ToWorker } from './stream-messages';

export enum HelloMode {
  view = 0,
  control = 1,
  /** A small picture in a list: 360p at 30 FPS, cannot act. */
  preview = 2,
}

export type Phase = 'connecting' | 'live' | 'retrying' | 'stopped';

const RETRY_MS = [1000, 2000, 4000, 8000, 15000];
/** How long NOT_FOUND / HTTP 404 is retried after the session was live for this instance. */
const NOT_FOUND_GRACE_MS = 4 * 60_000;

/** Answers that will not change by trying again on our own. */
const FINAL: readonly number[] = [
  Code.UNAUTHORIZED,
  Code.FORBIDDEN,
  Code.NOT_FOUND,
  Code.PROTOCOL_VERSION,
  Code.INSTANCE_NOT_RUNNING,
];

/** Those that may pass by themselves when it worked before: the host or the machine restarts. */
const COMES_BACK: readonly number[] = [Code.NOT_FOUND, Code.INSTANCE_NOT_RUNNING];

/** By the `arg` of MACRO_ENDED. */
const MACRO_END = [
  'Macro đã chạy xong.',
  'Đã dừng macro.',
  'Macro bị ngắt vì mất kết nối với máy ảo.',
];
/** Status codes that can be the answer to a Quality message that was not accepted. */
const QUALITY_REFUSED: readonly number[] = [
  Code.LEASE_HELD_BY_OTHER,
  Code.FORBIDDEN,
  Code.RATE_LIMITED,
];
/** Stream errors cleared when the next picture configuration arrives. */
const STREAM_ERROR: readonly number[] = [
  Code.INSTANCE_NOT_RUNNING,
  Code.SOURCE_CHANGED,
  Code.CAPTURE_FAILED,
  Code.WINDOW_MINIMIZED,
  Code.ACTION_UNSUPPORTED, // no ADB, which a machine that starts may only lack for a while
];

/**
 * One viewed instance: connection and stream state. Provided by the viewer component.
 * Control needs no request: the server gives it to whoever may operate the instance and acts first.
 */
@Injectable()
export class ViewerSession {
  private readonly api = inject(Api);

  readonly phase = signal<Phase>('connecting');
  readonly stopReason = signal('');
  readonly notice = signal('');
  readonly hasPicture = signal(false);
  readonly picture = signal<Size>({ width: 0, height: 0 });
  private readonly prefs = loadPrefs();
  readonly preset = signal(this.prefs.preset);
  readonly stats = signal<StatsMessage | null>(null);
  readonly fps = signal<number | null>(null);
  readonly rttMs = signal<number | null>(null);
  /** A macro is playing; the server ignores this client's own touches until it ends. */
  readonly macroRunning = signal(false);
  readonly live = computed(() => this.phase() === 'live');

  private worker: Worker | null = null;
  private player: MsePlayer | null = null;
  private instanceId = '';
  private view: Size = { width: 0, height: 0 };
  private attempt = 0;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  /** Counts connects and stops, so a late ticket answer for an old one is ignored. */
  private generation = 0;
  private mode = HelloMode.view;
  /** What the worker still reports then is about the instance before. */
  private leaving = false;
  private confirmed = { preset: this.prefs.preset };
  private nextRequest = 1;
  private readonly requests = new Map<number, string>();
  private streamNotice = false;
  /** When this session last went live for the current instance, or null if never. */
  private lastLiveAt: number | null = null;
  private paused = false;

  constructor() {
    inject(DestroyRef).onDestroy(() => {
      this.generation++;
      clearTimeout(this.retryTimer);
      this.post({ type: 'close' });
      this.worker?.terminate();
      this.player?.close();
    });
  }

  /** Takes over the canvas, or the <video> where `pictureWay` says so; call once. */
  start(
    instanceId: string,
    screen: HTMLCanvasElement | HTMLVideoElement,
    view: Size,
    mode: HelloMode,
    maxPreset = Infinity,
  ): void {
    this.instanceId = instanceId;
    this.confirmed.preset = Math.min(this.confirmed.preset, maxPreset);
    this.mode = mode;
    this.view = view;
    this.worker = new Worker(new URL('./video.worker', import.meta.url), { type: 'module' });
    this.worker.onmessage = ({ data }: MessageEvent<FromWorker>) => this.receive(data);
    this.worker.onerror = () => this.stop('Không chạy được bộ giải mã hình. Hãy tải lại trang.');
    if (screen instanceof HTMLVideoElement) {
      this.player = new MsePlayer(
        screen,
        () => this.onPicture(),
        () => this.post({ type: 'broken' }),
      );
      this.post({ type: 'fragments' });
    } else {
      const canvas = screen.transferControlToOffscreen();
      this.post({ type: 'canvas', canvas, decoder: this.prefs.decoder }, [canvas]);
    }
    void this.connect();
  }

  /** Shows another instance on the same canvas, with the quality in use now. */
  switchTo(instanceId: string): void {
    if (!this.worker || instanceId === this.instanceId) return;
    this.instanceId = instanceId;
    this.paused = false;
    this.leaving = true;
    this.post({ type: 'close' });
    this.disconnected();
    this.lastLiveAt = null;
    this.setNotice('');
    this.macroRunning.set(false);
    this.reconnect();
  }

  /** Closes the stream while the tab is hidden without marking the session as stopped. */
  pause(): void {
    if (!this.worker || this.paused || this.phase() === 'stopped') return;
    this.paused = true;
    this.generation++;
    clearTimeout(this.retryTimer);
    this.leaving = true;
    this.post({ type: 'close' });
    this.disconnected();
  }

  /** Reconnects after pause(), unless a final error stopped the session. */
  resume(): void {
    if (!this.paused) return;
    this.paused = false;
    if (this.phase() === 'stopped') return;
    // The time in the background does not count.
    if (this.lastLiveAt !== null) this.lastLiveAt = Date.now();
    this.reconnect();
  }

  reconnect(): void {
    this.attempt = 0;
    void this.connect();
  }

  send(message: Uplink): void {
    const data = encodeUplink(message).buffer;
    this.post({ type: 'send', data }, [data]);
  }

  sendText(text: string): void {
    for (const part of splitText(text.replace(/\r\n?/g, '\n'))) {
      this.send({ type: 'text', text: part });
    }
  }

  action(action: number, label: string): void {
    this.send({ type: 'action', req_id: this.track(label), action });
  }

  stopMacro(): void {
    const req_id = this.track('Dừng macro');
    this.send({ type: 'macro', act: 0, req_id, name: '' });
  }

  setQuality(preset: number): void {
    this.preset.set(preset);
    this.send({ type: 'quality', preset, encoder: 0 });
  }

  private track(label: string): number {
    const id = this.nextRequest;
    this.nextRequest = (id % 65535) + 1;
    this.requests.set(id, label);
    return id;
  }

  private post(message: ToWorker, transfer: Transferable[] = []): void {
    this.worker?.postMessage(message, transfer);
  }

  private async connect(): Promise<void> {
    const generation = ++this.generation;
    clearTimeout(this.retryTimer);
    this.phase.set(this.attempt ? 'retrying' : 'connecting');
    let ticket: string;
    try {
      ({ ticket } = await this.api.ticket(this.instanceId));
    } catch (error) {
      if (generation !== this.generation) return;
      const code = errorCode(error);
      const status = error instanceof HttpErrorResponse ? error.status : 0;
      if (FINAL.includes(code ?? -1) || [401, 403, 404].includes(status)) {
        if ((code === Code.NOT_FOUND || status === 404) && this.canWaitForInstance()) {
          this.retry();
        } else {
          this.stop(errorText(error));
        }
      } else {
        this.retry();
      }
      return;
    }
    if (generation !== this.generation) return;
    const path = `/ws/${encodeURIComponent(this.instanceId)}?ticket=${encodeURIComponent(ticket)}`;
    const url = new URL(path, location.origin.replace(/^http/, 'ws')).href;
    const hello = encodeUplink({
      type: 'hello',
      proto: PROTOCOL_VERSION,
      mode: this.mode, // a refused control still leaves the view open
      preset: this.confirmed.preset,
      encoder: 0,
      view_w: Math.min(65535, Math.round(this.view.width)),
      view_h: Math.min(65535, Math.round(this.view.height)),
    }).buffer;
    this.leaving = false;
    this.post({ type: 'connect', url, hello }, [hello]);
  }

  private retry(): void {
    this.disconnected();
    this.phase.set('retrying');
    const delay = RETRY_MS[Math.min(this.attempt++, RETRY_MS.length - 1)];
    // Up to 20% later, so clients do not all return at once after a server restart.
    this.retryTimer = setTimeout(() => void this.connect(), delay * (1 + Math.random() * 0.2));
  }

  private stop(reason: string): void {
    this.generation++;
    clearTimeout(this.retryTimer);
    this.disconnected();
    this.post({ type: 'close' });
    this.stopReason.set(reason);
    this.phase.set('stopped');
  }

  private canWaitForInstance(): boolean {
    return this.lastLiveAt !== null && Date.now() - this.lastLiveAt < NOT_FOUND_GRACE_MS;
  }

  private onPicture(): void {
    this.attempt = 0;
    this.hasPicture.set(true);
  }

  private disconnected(): void {
    if (this.phase() === 'live') this.lastLiveAt = Date.now();
    this.player?.close();
    this.hasPicture.set(false);
    this.stats.set(null);
    this.fps.set(null);
    this.rttMs.set(null);
    this.requests.clear();
  }

  private receive(event: FromWorker): void {
    // The worker may still report on a connection this side has already given up.
    if (this.phase() === 'stopped' || this.leaving || this.paused) return;
    switch (event.type) {
      case 'closed':
        this.retry();
        break;
      case 'undecodable':
        this.stop('Trình duyệt không giải mã được hình H.264. Hãy thử Chrome hoặc Edge bản mới.');
        break;
      case 'picture':
        this.onPicture();
        break;
      case 'fragment':
        this.player?.push(event.data, event.time, event.key, event.codec);
        break;
      case 'rtt':
        this.rttMs.set(Math.round(event.ms));
        break;
      case 'fps':
        this.fps.set(this.player ? this.player.fps() : event.fps);
        break;
      case 'message':
        this.onMessage(event.message);
    }
  }

  private setNotice(text: string, fromStream = false): void {
    this.streamNotice = fromStream;
    this.notice.set(text);
  }

  private onMessage(m: Extract<FromWorker, { type: 'message' }>['message']): void {
    switch (m.type) {
      case 'server_hello':
        this.macroRunning.set(false);
        if (m.result !== Code.OK) {
          // Other refusals close the socket, and the worker then reports 'closed'.
          if (
            FINAL.includes(m.result) &&
            !(COMES_BACK.includes(m.result) && this.canWaitForInstance())
          ) {
            this.stop(codeText(m.result));
          } else {
            this.setNotice(codeText(m.result));
          }
          return;
        }
        this.phase.set('live');
        this.setNotice('');
        this.picture.set({ width: m.width, height: m.height });
        this.confirmed = { preset: m.preset };
        this.preset.set(m.preset);
        break;
      case 'config':
        this.picture.set({ width: m.width, height: m.height });
        if (this.streamNotice) this.setNotice('');
        break;
      case 'stats':
        this.stats.set(m);
        break;
      case 'status':
        this.onStatus(m.code, m.arg);
        break;
      case 'action_result': {
        const request = this.requests.get(m.req_id);
        this.requests.delete(m.req_id);
        if (m.result !== Code.OK) {
          this.setNotice(`${request ?? 'Lệnh'}: ${codeText(m.result)}`);
        }
      }
    }
  }

  private onStatus(code: number, arg: number): void {
    switch (code) {
      case Code.LEASE_GRANTED:
        this.setNotice('');
        return;
      case Code.MACRO_RUNNING:
        this.macroRunning.set(true);
        this.setNotice('');
        return;
      case Code.MACRO_ENDED:
        this.macroRunning.set(false);
        this.setNotice(MACRO_END[arg] ?? MACRO_END[2]);
        return;
      case Code.LEASE_LOST:
        return; // the next touch or key takes it back
      case Code.QUALITY_CHANGED:
        // Everybody who watches hears of it, whoever made the change.
        this.confirmed = { preset: arg >> 8 };
        this.preset.set(this.confirmed.preset);
        return;
    }
    if (QUALITY_REFUSED.includes(code)) {
      this.preset.set(this.confirmed.preset);
    }
    this.setNotice(codeText(code), STREAM_ERROR.includes(code));
  }
}
