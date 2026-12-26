import { Component, inject, signal } from '@angular/core';
import { Api, type AuditEntry } from '../core/api';
import { errorText } from '../core/messages';
import { Hint, Icon } from '../shared/icon';

const dateTime = new Intl.DateTimeFormat('vi-VN', { dateStyle: 'short', timeStyle: 'medium' });

@Component({
  selector: 'app-audit',
  imports: [Hint, Icon],
  template: `
    <main class="page">
      <div class="heading">
        <h1>Nhật ký</h1>
        <button class="icon" appHint="Tải lại nhật ký" (click)="load()">
          <app-icon name="refresh-cw" />
        </button>
      </div>
      <p class="micro">200 thao tác gần nhất trên máy chủ.</p>
      <p class="message" role="alert">{{ error() }}</p>
      <div class="table-box">
        <table>
          <thead>
            <tr>
              <th scope="col">Thời gian</th>
              <th scope="col">Người dùng</th>
              <th scope="col">Thao tác</th>
              <th scope="col">Đối tượng</th>
              <th scope="col">Kết quả</th>
            </tr>
          </thead>
          <tbody>
            @for (e of entries(); track e.id) {
              <tr>
                <td>{{ time(e.at) }}</td>
                <td>{{ e.username ?? 'Không rõ' }}</td>
                <td>{{ e.action }}</td>
                <td>{{ e.target ?? '' }}</td>
                <td>{{ e.ok ? 'Thành công' : 'Thất bại' }}</td>
              </tr>
            }
          </tbody>
        </table>
      </div>
    </main>
  `,
})
export class Audit {
  private readonly api = inject(Api);
  protected readonly entries = signal<AuditEntry[]>([]);
  protected readonly error = signal('');

  constructor() {
    void this.load();
  }

  /** The contract does not say whether `at` is seconds or milliseconds; seconds stay below 1e11 until year 5138. */
  protected time(at: number): string {
    return dateTime.format(at < 1e11 ? at * 1000 : at);
  }

  protected async load(): Promise<void> {
    try {
      this.entries.set(await this.api.audit());
      this.error.set('');
    } catch (error) {
      this.error.set(errorText(error));
    }
  }
}
