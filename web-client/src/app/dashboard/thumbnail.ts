import {
  Component,
  DestroyRef,
  ElementRef,
  afterNextRender,
  effect,
  inject,
  input,
  signal,
} from '@angular/core';
import { thumbnailUrl } from '../core/api';

const REFRESH_MS = 5000;

/** Picture of a running instance, refreshed only while the tab and the card are on screen. */
@Component({
  selector: 'app-thumbnail',
  template: `
    @if (off()) {
      <span>Host đang tắt</span>
    } @else if (running()) {
      @if (src(); as url) {
        <img
          [src]="url"
          [hidden]="failed()"
          alt=""
          (load)="settled(true)"
          (error)="settled(false)"
        />
      }
      @if (failed()) {
        <span>Chưa có ảnh</span>
      }
    } @else {
      <span>Máy chưa chạy</span>
    }
  `,
})
export class Thumbnail {
  readonly instanceId = input.required<string>();
  readonly running = input.required<boolean>();
  readonly off = input(false);

  protected readonly src = signal('');
  protected readonly failed = signal(false);
  private onScreen = false;
  private lastFetch = -Infinity;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    const host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
    const destroyRef = inject(DestroyRef);
    const refresh = () => this.refresh();

    afterNextRender(() => {
      const observer = new IntersectionObserver(([entry]) => {
        this.onScreen = entry.isIntersecting;
        this.refresh();
      });
      observer.observe(host);
      document.addEventListener('visibilitychange', refresh);
      destroyRef.onDestroy(() => {
        observer.disconnect();
        document.removeEventListener('visibilitychange', refresh);
        clearTimeout(this.timer);
        this.onScreen = false;
      });
    });
    effect(() => {
      if (this.off()) {
        clearTimeout(this.timer);
        this.src.set('');
        this.failed.set(false);
        return;
      }
      if (this.running()) {
        this.lastFetch = -Infinity;
        this.refresh();
      }
    });
  }

  protected settled(ok: boolean): void {
    this.failed.set(!ok);
    this.refresh();
  }

  private refresh(): void {
    clearTimeout(this.timer);
    if (!this.onScreen || document.hidden || this.off() || !this.running()) return;
    const wait = this.lastFetch + REFRESH_MS - performance.now();
    if (wait > 0) {
      this.timer = setTimeout(() => this.refresh(), wait);
      return;
    }
    this.lastFetch = performance.now();
    this.src.set(thumbnailUrl(this.instanceId(), Date.now()));
  }
}
