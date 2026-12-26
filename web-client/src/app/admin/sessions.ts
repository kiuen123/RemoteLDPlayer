import { Component, inject, signal, viewChild } from '@angular/core';
import { Api, type Sessions, type Slot } from '../core/api';
import { errorText } from '../core/messages';
import { pollWhileVisible } from '../core/poll';
import { Confirm } from '../shared/confirm';
import { Hint, Icon } from '../shared/icon';

@Component({
  selector: 'app-sessions',
  imports: [Confirm, Hint, Icon],
  template: `
    <main class="page">
      <div class="heading">
        <h1>Phiên</h1>
      </div>
      <p class="message" role="alert">{{ error() }}</p>
      <div class="table-box">
        <table>
          <thead>
            <tr>
              <th scope="col">Máy</th>
              <th scope="col">Người xem</th>
              <th scope="col">FPS</th>
              <th scope="col">Tốc độ hình</th>
              <th scope="col">Người điều khiển</th>
            </tr>
          </thead>
          <tbody>
            @for (s of sessions()?.slots; track s.instance_id) {
              <tr>
                <td>{{ nameOf(s) }}</td>
                <td>{{ s.viewers }}</td>
                <td>{{ s.fps }}</td>
                <td>{{ whole.format(s.bitrate_kbps) }} kbps</td>
                <td>
                  @if (s.lease_user) {
                    <div class="row">
                      {{ s.lease_user }}
                      <button
                        class="icon"
                        [appHint]="'Thu hồi quyền điều khiển ' + nameOf(s)"
                        (click)="revoke(s)"
                      >
                        <app-icon name="user-x" />
                      </button>
                    </div>
                  } @else {
                    Chưa có
                  }
                </td>
              </tr>
            }
          </tbody>
        </table>
      </div>
      @if (sessions()?.slots?.length === 0) {
        <p>Chưa có máy nào đang được xem.</p>
      }
      <app-confirm />
    </main>
  `,
})
export class SessionsPage {
  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);
  protected readonly sessions = signal<Sessions | null>(null);
  protected readonly error = signal('');
  protected readonly whole = new Intl.NumberFormat('vi-VN');
  private readonly names = signal<ReadonlyMap<string, string>>(new Map());
  private readonly refresh = pollWhileVisible(async () => {
    try {
      const [sessions, instances] = await Promise.all([this.api.sessions(), this.api.instances()]);
      this.sessions.set(sessions);
      this.names.set(new Map(instances.map((i) => [i.id, i.name])));
      this.error.set('');
    } catch (error) {
      this.error.set(errorText(error));
    }
  }, 3000);

  protected nameOf(s: Slot): string {
    return this.names().get(s.instance_id) ?? s.instance_id;
  }

  protected async revoke(s: Slot): Promise<void> {
    const title = `Thu hồi quyền điều khiển ${this.nameOf(s)}?`;
    const body = `${s.lease_user} sẽ ngừng điều khiển, nhưng lấy lại được khi chạm tiếp. Muốn chặn hẳn, hãy bỏ gán máy.`;
    if (!(await this.confirm().ask(title, body, 'Thu hồi quyền'))) return;
    try {
      await this.api.revokeLease(s.instance_id);
      this.refresh();
    } catch (error) {
      this.error.set(errorText(error));
    }
  }
}
