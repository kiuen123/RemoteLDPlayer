import {
  Component,
  DestroyRef,
  type ElementRef,
  afterNextRender,
  afterRenderEffect,
  computed,
  effect,
  inject,
  input,
  signal,
  viewChild,
} from '@angular/core';
import { Router, RouterLink } from '@angular/router';
import { Api, type Instance, type Macro } from '../core/api';
import { Auth } from '../core/auth';
import { errorText } from '../core/messages';
import { pollWhileVisible } from '../core/poll';
import { parseTimes } from '../dashboard/labels';
import { Hint, Icon } from '../shared/icon';
import { attachInput } from './input-controller';
import { InputState } from './input-state';
import { pictureWay } from './picture-way';
import { HelloMode, ViewerSession } from './viewer-session';

const TABS_REFRESH_MS = 5000;
const HIDE_PAUSE_MS = 30_000;
const kbps = new Intl.NumberFormat('vi-VN');

function missingSupport(): string {
  return pictureWay()
    ? ''
    : 'Trình duyệt này không giải mã được hình H.264. Hãy dùng Chrome hoặc Edge bản mới.';
}

@Component({
  selector: 'app-viewer',
  imports: [RouterLink, Hint, Icon],
  providers: [ViewerSession],
  template: `
    <main class="viewer">
      <div #screen class="screen">
        <nav #tabs class="tabs" aria-label="Máy đang chạy">
          @for (i of tabInstances(); track i.id) {
            <a
              [routerLink]="['/view', i.id]"
              [replaceUrl]="true"
              [attr.aria-current]="i.id === id() ? 'page' : null"
              (click)="focusStage()"
              >{{ i.name }}</a
            >
          }
        </nav>
        <div
          #stage
          class="stage"
          role="application"
          tabindex="0"
          aria-describedby="stage-hint"
          [attr.aria-label]="'Màn hình ' + name()"
          [class.controlling]="controlling()"
          [style.--ratio]="ratio()"
        >
          @if (asVideo) {
            <video #picture muted playsinline disablepictureinpicture></video>
          } @else {
            <canvas #picture></canvas>
          }
          @if (unsupported || !session.hasPicture()) {
            <div class="overlay">
              <p role="status">{{ overlay() }}</p>
              @if (!unsupported && session.phase() === 'stopped') {
                <button class="icon primary" appHint="Kết nối lại" (click)="session.reconnect()">
                  <app-icon name="refresh-cw" />
                </button>
              }
            </div>
          }
        </div>
        <div class="keys" role="group" aria-label="Phím của máy ảo">
          @if (auth.canOperate()) {
            @for (a of actions; track a.id) {
              <button
                class="icon"
                [disabled]="!controlling()"
                [appHint]="a.text"
                (click)="session.action(a.id, a.text)"
              >
                <app-icon [name]="a.icon" />
              </button>
            }
          }
          <button
            class="icon turn"
            [disabled]="tabInstances().length < 2"
            appHint="Máy trước"
            (click)="switchBy('previous')"
          >
            <app-icon name="chevron-left" />
          </button>
          <button
            class="icon turn"
            [disabled]="tabInstances().length < 2"
            appHint="Máy sau"
            (click)="switchBy('next')"
          >
            <app-icon name="chevron-right" />
          </button>
          <button
            #lastKey
            class="icon"
            [appHint]="fullscreen() ? 'Thoát toàn màn hình' : 'Toàn màn hình'"
            (click)="toggleFullscreen()"
          >
            <app-icon [name]="fullscreen() ? 'minimize' : 'maximize'" />
          </button>
        </div>
      </div>

      <div class="side">
        <div class="heading">
          <a class="icon" routerLink="/" appHint="Về danh sách máy">
            <app-icon name="arrow-left" />
          </a>
          <h1>{{ name() }}</h1>
        </div>
        <dl class="numbers">
          <div>
            <dt>FPS</dt>
            <dd data-testid="fps">{{ session.fps() ?? '...' }}</dd>
          </div>
          <div>
            <dt>Trễ mạng</dt>
            <dd data-testid="rtt">
              {{ session.rttMs() === null ? '...' : session.rttMs() + ' ms' }}
            </dd>
          </div>
          <div>
            <dt>Tốc độ hình</dt>
            <dd data-testid="bitrate">{{ bitrate() }}</dd>
          </div>
        </dl>

        <p class="message" role="status">{{ session.notice() }}</p>

        @if (auth.canOperate()) {
          <section class="stack" aria-labelledby="macro-title">
            <h2 id="macro-title">Macro</h2>
            @if (macroError()) {
              <p class="message" role="alert">{{ macroError() }}</p>
            }
            @if (macros(); as list) {
              @if (list.length) {
                <label class="field">
                  Số lần (0 là vô hạn)
                  <input
                    type="number"
                    min="0"
                    max="9999"
                    step="1"
                    inputmode="numeric"
                    [value]="timesInput()"
                    [disabled]="!controlling() || session.macroRunning()"
                    (input)="timesInput.set(valueOf($event))"
                  />
                </label>
              }
              <ul class="macros">
                @for (m of list; track m.name) {
                  <li>
                    <button
                      class="icon primary"
                      [disabled]="!controlling() || session.macroRunning() || times() === null"
                      [appHint]="'Chạy ' + m.name"
                      (click)="runMacro(m.name)"
                    >
                      <app-icon name="play" />
                    </button>
                    <span
                      >{{ m.name }}<br /><span class="micro">{{ duration(m) }}</span></span
                    >
                  </li>
                } @empty {
                  <li>Máy này chưa có macro nào. Hãy ghi macro trong LDPlayer.</li>
                }
              </ul>
              @if (list.length) {
                <div class="row">
                  <button
                    class="icon"
                    [disabled]="!session.macroRunning()"
                    appHint="Dừng macro"
                    (click)="session.stopMacro()"
                  >
                    <app-icon name="square" />
                  </button>
                  <p class="micro" role="status">
                    @if (session.macroRunning()) {
                      {{ macroProgress() }}
                    } @else {
                      Macro vẫn chạy tiếp khi bạn đóng trang.
                    }
                  </p>
                </div>
              }
            }
          </section>

          <section class="stack" aria-labelledby="control-title">
            <h2 id="control-title">Gõ chữ</h2>
            <form class="send" (submit)="sendText($event)">
              <label class="field">
                Gõ chữ gửi vào máy ảo
                <input name="text" autocomplete="off" [disabled]="!controlling()" />
              </label>
              <button class="icon" [disabled]="!controlling()" appHint="Gửi chữ">
                <app-icon name="send" />
              </button>
            </form>
            <p id="stage-hint" class="micro">
              Chọn ô nhập trong máy ảo trước rồi mới gửi. Bạn cũng gõ và chạm thẳng lên hình được.
              Thu phóng bằng hai ngón hoặc Ctrl + lăn chuột. Ctrl+Alt+Q đưa bàn phím ra khỏi hình.
              Ctrl+Alt+PageUp/PageDown hoặc Ctrl+Alt+1..9 chuyển máy.
            </p>
          </section>
        } @else {
          <p id="stage-hint" class="micro">
            Tài khoản của bạn chỉ xem được hình. Ctrl+Alt+PageUp/PageDown hoặc Ctrl+Alt+1..9 chuyển
            máy.
          </p>
        }

        <section class="stack" aria-labelledby="quality-title">
          <h2 id="quality-title">Chất lượng hình</h2>
          <label class="field">
            Độ nét
            <select
              #preset
              [value]="session.preset()"
              [disabled]="!canSetQuality()"
              (change)="session.setQuality(+preset.value)"
            >
              <option value="0">Tiết kiệm (360p, 30 FPS)</option>
              <option value="1">HD (720p, 30 FPS)</option>
              <option value="2">HD mượt (720p, 60 FPS)</option>
              <option value="3">Full HD (1080p, 30 FPS)</option>
              <option value="4">Full HD mượt (1080p, 60 FPS)</option>
            </select>
          </label>
          @if (upscaleNote(); as note) {
            <p class="micro">{{ note }}</p>
          }
          <p class="micro">Thay đổi áp dụng cho mọi người đang xem máy này.</p>
        </section>
      </div>
    </main>
  `,
})
export class Viewer {
  readonly id = input.required<string>();

  protected readonly auth = inject(Auth);
  protected readonly session = inject(ViewerSession);
  private readonly api = inject(Api);
  private readonly router = inject(Router);

  protected readonly unsupported = missingSupport();
  protected readonly asVideo = pictureWay() === 'video';
  protected readonly actions = [
    { id: 1, text: 'Quay lại', icon: 'undo-2' },
    { id: 2, text: 'Màn hình chính', icon: 'house' },
    { id: 3, text: 'Gần đây', icon: 'layers' },
    { id: 4, text: 'Tăng âm', icon: 'volume-2' },
    { id: 5, text: 'Giảm âm', icon: 'volume-1' },
    { id: 6, text: 'Lắc máy', icon: 'vibrate' },
  ];
  private readonly allInstances = signal<Instance[]>([]);
  private readonly currentInstance = computed(
    () => this.allInstances().find((i) => i.id === this.id()) ?? null,
  );
  protected readonly tabInstances = computed(() => {
    const id = this.id();
    const list = this.allInstances().filter((i) => i.state === 'running' || i.id === id);
    if (list.some((i) => i.id === id)) return list;
    return [...list, { id, name: id }];
  });
  protected readonly name = computed(() => this.currentInstance()?.name || this.id());
  protected readonly upscaleNote = computed(() => {
    const p = this.session.preset();
    if (p !== 3 && p !== 4) return '';
    const inst = this.currentInstance();
    if (!inst || Math.max(inst.width, inst.height) >= 1920) return '';
    return `Android trong máy này chạy ${inst.width}x${inst.height}, nên Full HD chỉ phóng to hình, không thêm chi tiết.`;
  });
  protected readonly macros = signal<Macro[] | null>(null);
  protected readonly macroError = signal('');
  protected readonly timesInput = signal('1');
  protected readonly times = computed(() => parseTimes(this.timesInput()));
  protected readonly macroProgress = computed(() => {
    const inst = this.currentInstance();
    const lap = inst?.macro_lap ?? 1;
    const times = inst?.macro_times ?? 1;
    const head =
      times === 0
        ? `Đang chạy macro, lần ${lap}, lặp vô hạn.`
        : times > 1
          ? `Đang chạy macro, lần ${lap}/${times}.`
          : 'Đang chạy macro.';
    return `${head} Bạn vẫn chạm và gõ được, nhưng chạm cùng lúc với macro thì game có thể hiểu là hai ngón.`;
  });
  protected readonly fullscreen = signal(false);

  protected readonly controlling = computed(() => this.session.live() && this.auth.canOperate());
  protected readonly canSetQuality = this.controlling;
  protected readonly ratio = computed(() => {
    const { width, height } = this.session.picture();
    return height ? width / height : 16 / 9;
  });
  protected readonly bitrate = computed(() => {
    const stats = this.session.stats();
    return stats ? `${kbps.format(stats.bitrate_kbps)} kbps` : '...';
  });
  protected readonly overlay = computed(() => {
    if (this.unsupported) return this.unsupported;
    switch (this.session.phase()) {
      case 'connecting':
        return 'Đang kết nối.';
      case 'retrying':
        return 'Mất kết nối. Đang thử kết nối lại.';
      case 'stopped':
        return this.session.stopReason();
      case 'live':
        return 'Đã kết nối. Đang đợi hình.';
    }
  });

  private readonly tabs = viewChild.required<ElementRef<HTMLElement>>('tabs');
  private readonly stage = viewChild.required<ElementRef<HTMLElement>>('stage');
  private readonly screen = viewChild.required<ElementRef<HTMLElement>>('screen');
  private readonly picture =
    viewChild.required<ElementRef<HTMLCanvasElement | HTMLVideoElement>>('picture');
  private readonly lastKey = viewChild.required<ElementRef<HTMLButtonElement>>('lastKey');
  private readonly keys = new InputState(
    (message) => this.session.send(message),
    (callback) => requestAnimationFrame(callback),
  );
  private started = false;
  private currentId = '';
  private macroGen = 0;

  constructor() {
    const listeners = new AbortController();
    let hideTimer: ReturnType<typeof setTimeout> | undefined;
    inject(DestroyRef).onDestroy(() => {
      clearTimeout(hideTimer);
      this.keys.releaseAll();
      listeners.abort();
    });
    const onVisibility = () => {
      clearTimeout(hideTimer);
      hideTimer = undefined;
      if (document.hidden) {
        hideTimer = setTimeout(() => {
          hideTimer = undefined;
          this.keys.releaseAll();
          this.session.pause();
        }, HIDE_PAUSE_MS);
      } else {
        this.session.resume();
      }
    };
    document.addEventListener('visibilitychange', onVisibility, { signal: listeners.signal });
    if (document.hidden) onVisibility(); // opened in the background
    pollWhileVisible(async () => {
      try {
        this.allInstances.set(await this.api.instances());
      } catch {
        // Keep the last list; the id is shown when nothing has loaded yet.
      }
    }, TABS_REFRESH_MS);

    effect(() => {
      if (!this.controlling()) this.keys.releaseAll();
    });

    effect(() => {
      const nextId = this.id();
      if (!this.started || nextId === this.currentId) return;
      this.keys.releaseAll();
      this.currentId = nextId;
      if (!this.unsupported) this.session.switchTo(nextId);
      void this.loadMacros(nextId);
    });

    // Not on every poll, which would undo the user's own scrolling, and never the page itself.
    const count = computed(() => this.tabInstances().length);
    afterRenderEffect(() => {
      this.id();
      count();
      const strip = this.tabs().nativeElement;
      const tab = strip.querySelector('[aria-current="page"]')?.getBoundingClientRect();
      const box = strip.getBoundingClientRect();
      if (tab && (tab.left < box.left || tab.right > box.right)) {
        strip.scrollLeft += tab.left - box.left - (box.width - tab.width) / 2;
      }
    });

    afterNextRender(() => {
      this.currentId = this.id();
      void this.loadMacros(this.currentId);
      document.addEventListener(
        'fullscreenchange',
        () => this.fullscreen.set(!!document.fullscreenElement),
        { signal: listeners.signal },
      );
      if (this.unsupported) {
        this.started = true;
        return;
      }
      const stage = this.stage().nativeElement;
      attachInput(
        stage,
        this.keys,
        {
          active: () => this.controlling(),
          picture: () => this.session.picture(),
          text: (text) => this.session.sendText(text),
          leave: () => this.leaveStage(),
          switchTo: (where) => this.switchBy(where),
        },
        listeners.signal,
      );
      const view = {
        width: stage.clientWidth * devicePixelRatio,
        height: stage.clientHeight * devicePixelRatio,
      };
      const mode = this.auth.canOperate() ? HelloMode.control : HelloMode.view;
      this.session.start(this.currentId, this.picture().nativeElement, view, mode);
      this.started = true;
    });
  }

  protected focusStage(): void {
    this.stage().nativeElement.focus({ preventScroll: true });
  }

  protected switchBy(where: 'previous' | 'next' | number): void {
    const list = this.tabInstances();
    if (list.length < 2) return;
    const current = list.findIndex((i) => i.id === this.id());
    let target: number;
    if (where === 'previous') {
      target = current < 0 ? list.length - 1 : (current - 1 + list.length) % list.length;
    } else if (where === 'next') {
      target = current < 0 ? 0 : (current + 1) % list.length;
    } else {
      target = where - 1;
      if (target < 0 || target >= list.length) return;
    }
    const next = list[target];
    if (!next || next.id === this.id()) return;
    void this.router.navigate(['/view', next.id], { replaceUrl: true });
    this.focusStage();
  }

  protected valueOf(event: Event): string {
    return (event.target as HTMLInputElement).value;
  }

  protected async runMacro(name: string): Promise<void> {
    const times = this.times();
    if (times === null) return;
    const gen = this.macroGen;
    const targetId = this.id();
    this.macroError.set('');
    try {
      await this.api.runMacro(targetId, name, times);
    } catch (error) {
      if (gen !== this.macroGen) return;
      this.macroError.set(errorText(error));
    }
  }

  protected sendText(event: SubmitEvent): void {
    event.preventDefault();
    const field = (event.target as HTMLFormElement).elements.namedItem('text') as HTMLInputElement;
    this.session.sendText(field.value);
    field.value = '';
  }

  protected async toggleFullscreen(): Promise<void> {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await this.screen().nativeElement.requestFullscreen();
  }

  protected duration(m: Macro): string {
    const seconds = Math.round(m.duration_ms / 1000);
    return seconds < 60
      ? `${seconds} giây`
      : `${Math.floor(seconds / 60)} phút ${seconds % 60} giây`;
  }

  private async leaveStage(): Promise<void> {
    if (document.fullscreenElement) await document.exitFullscreen();
    this.lastKey().nativeElement.focus();
  }

  private async loadMacros(instanceId: string): Promise<void> {
    const gen = ++this.macroGen;
    this.macros.set(null);
    this.macroError.set('');
    if (!this.auth.canOperate()) return;
    try {
      const list = await this.api.macros(instanceId);
      if (gen !== this.macroGen) return;
      this.macros.set(list);
    } catch (error) {
      if (gen !== this.macroGen) return;
      this.macroError.set(`Chưa tải được danh sách macro. ${errorText(error)}`);
    }
  }
}
