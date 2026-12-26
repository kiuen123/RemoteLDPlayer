import { Component, type ElementRef, inject, signal, viewChild } from '@angular/core';
import { Api, type Instance, type Notification } from '../core/api';
import { errorText } from '../core/messages';

const dateTime = new Intl.DateTimeFormat('vi-VN', { dateStyle: 'short', timeStyle: 'short' });

/** What the apps of one instance have posted. */
@Component({
  selector: 'app-notification-list',
  template: `
    <dialog #dialog aria-labelledby="notifications-title">
      <form method="dialog" class="stack">
        <h2 id="notifications-title">Thông báo của {{ name() }}</h2>
        <p class="message" role="alert">{{ error() }}</p>
        @if (list(); as list) {
          <ul class="stack">
            @for (n of list; track $index) {
              <li class="notice">
                <h3>{{ n.title || n.package }}</h3>
                <p>{{ n.text }}</p>
                <p class="micro">{{ n.package }}{{ time(n) }}</p>
              </li>
            } @empty {
              <li>Không còn thông báo nào.</li>
            }
          </ul>
        } @else if (!error()) {
          <p role="status">Đang tải thông báo.</p>
        }
        <div class="row">
          <button class="btn">Đóng</button>
        </div>
      </form>
    </dialog>
  `,
})
export class NotificationList {
  private readonly api = inject(Api);
  private readonly dialog = viewChild.required<ElementRef<HTMLDialogElement>>('dialog');
  private opened = 0;
  protected readonly name = signal('');
  protected readonly list = signal<Notification[] | null>(null);
  protected readonly error = signal('');

  async open(instance: Instance): Promise<void> {
    const turn = ++this.opened;
    this.name.set(instance.name);
    this.list.set(null);
    this.error.set('');
    this.dialog().nativeElement.showModal();
    // A slow answer must not appear under the name of the instance that was opened next.
    try {
      const list = await this.api.notifications(instance.id);
      if (turn === this.opened) this.list.set(list);
    } catch (error) {
      if (turn === this.opened) this.error.set(errorText(error));
    }
  }

  protected time(n: Notification): string {
    return n.at === null ? '' : ` · ${dateTime.format(n.at * 1000)}`;
  }
}
