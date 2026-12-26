import {
  Component,
  DestroyRef,
  ElementRef,
  afterNextRender,
  computed,
  effect,
  inject,
  input,
  viewChild,
} from '@angular/core';
import { attachInput } from '../viewer/input-controller';
import { InputState } from '../viewer/input-state';
import { pictureWay } from '../viewer/picture-way';
import { HelloMode, ViewerSession } from '../viewer/viewer-session';
import { Thumbnail } from './thumbnail';

const HD = 1;

/** Small live video on a card: of a machine that plays a macro, or to touch and type on. */
@Component({
  selector: 'app-live-picture',
  imports: [Thumbnail],
  providers: [ViewerSession],
  template: `
    @if (way === 'video') {
      <video #picture muted playsinline disablepictureinpicture [hidden]="!showing()"></video>
    } @else {
      <canvas #picture [hidden]="!showing()"></canvas>
    }
    @if (!showing()) {
      <app-thumbnail [instanceId]="instanceId()" [running]="true" />
    }
  `,
  host: {
    '[class.controlling]': 'control()',
    '[attr.role]': "control() ? 'application' : null",
    '[attr.tabindex]': 'control() ? 0 : null',
    '[attr.aria-label]': 'control() ? label() : null',
  },
})
export class LivePicture {
  readonly instanceId = input.required<string>();
  /** Fixed for the life of the component. */
  readonly control = input(false);
  readonly label = input('');
  protected readonly session = inject(ViewerSession);
  protected readonly way = pictureWay();
  protected readonly stopped = computed(() => this.session.phase() === 'stopped');
  protected readonly showing = computed(
    () => !!this.way && this.session.hasPicture() && !this.stopped(),
  );
  /** What the person at this card has to know, for example that somebody else has the control. */
  readonly notice = computed(() =>
    this.stopped() ? this.session.stopReason() : this.session.notice(),
  );
  private readonly picture =
    viewChild.required<ElementRef<HTMLCanvasElement | HTMLVideoElement>>('picture');

  constructor() {
    const host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
    const keys = new InputState(
      (message) => this.session.send(message),
      (callback) => requestAnimationFrame(callback),
    );
    const listeners = new AbortController();
    inject(DestroyRef).onDestroy(() => {
      keys.releaseAll();
      listeners.abort();
    });
    effect(() => {
      if (!this.session.live()) keys.releaseAll();
    });

    afterNextRender(() => {
      if (!this.way) return;
      const picture = this.picture().nativeElement;
      if (!this.control()) {
        const view = { width: 640, height: 360 };
        this.session.start(this.instanceId(), picture, view, HelloMode.preview);
        return;
      }
      attachInput(
        host,
        keys,
        {
          active: () => this.session.live(),
          picture: () => this.session.picture(),
          text: (text) => this.session.sendText(text),
          leave: () => host.closest('.card')?.querySelector<HTMLElement>('.mode')?.focus(),
          switchTo: () => {}, // there are no tabs here
        },
        listeners.signal,
      );
      const view = {
        width: host.clientWidth * devicePixelRatio,
        height: host.clientHeight * devicePixelRatio,
      };
      // Full HD would only enlarge the window of the emulator, which a card cannot show.
      this.session.start(this.instanceId(), picture, view, HelloMode.control, HD);
    });
  }
}
