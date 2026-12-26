import { Component, computed, inject, signal, viewChild } from '@angular/core';
import { Api } from '../core/api';
import { HostWindow } from '../core/host-window';
import { errorCode, errorText } from '../core/messages';
import { type Prefs, type Theme, loadPrefs, savePrefs } from '../core/prefs';
import { Code } from '../core/protocol/codec';
import { applyTheme } from '../core/theme';
import { Confirm } from '../shared/confirm';
import { Icon } from '../shared/icon';

@Component({
  selector: 'app-settings',
  imports: [Confirm, Icon],
  template: `
    <main class="page settings">
      <div class="heading">
        <h1>Cài đặt</h1>
        <p class="message" role="alert">{{ error() }}</p>
        <p class="message" role="status">{{ done() }}</p>
      </div>

      @if (host.inside) {
        <section class="settings-group" aria-labelledby="host-title">
          <div>
            <h2 id="host-title">Chương trình host</h2>
            <p class="micro">Đóng cửa sổ thì host vẫn chạy ngầm.</p>
          </div>
          <div class="settings-rows">
            <div class="setting">
              <span class="setting-icon"><app-icon name="power" /></span>
              <div>
                <strong>Tự chạy cùng Windows</strong>
                <p class="micro">Host tự chạy ngầm khi bạn đăng nhập Windows.</p>
              </div>
              <input
                type="checkbox"
                class="setting-check"
                aria-label="Tự chạy cùng Windows"
                [checked]="host.autostart() === true"
                [disabled]="host.autostart() === null"
                (change)="host.send('autostart')"
              />
            </div>

            <div class="setting">
              <span class="setting-icon"><app-icon name="external-link" /></span>
              <div>
                <strong>Mở bằng trình duyệt</strong>
                <p class="micro">Dùng trang này trong Chrome, Edge hoặc trình duyệt khác.</p>
              </div>
              <button class="btn" aria-label="Mở bằng trình duyệt" (click)="host.send('browser')">
                Mở
              </button>
            </div>

            <div class="setting">
              <span class="setting-icon"><app-icon name="folder-open" /></span>
              <div>
                <strong>Thư mục log</strong>
                <p class="micro">Nhật ký hoạt động của host, giữ 14 ngày gần nhất.</p>
              </div>
              <button class="btn" aria-label="Mở thư mục log" (click)="host.send('logs')">
                Mở
              </button>
            </div>

            <div class="setting">
              <span class="setting-icon"><app-icon name="user-plus" /></span>
              <div>
                <strong>Quản trị viên mới</strong>
                <p class="micro">Mở cửa sổ lệnh để đặt mật khẩu và quét mã xác thực.</p>
              </div>
              <button class="btn" aria-label="Tạo quản trị viên" (click)="host.send('admin')">
                Tạo
              </button>
            </div>

            <div class="setting">
              <span class="setting-icon"><app-icon name="power-off" /></span>
              <div>
                <strong>Tắt host</strong>
                <p class="micro">Người đang xem và macro đang chạy sẽ bị ngắt.</p>
              </div>
              <button class="btn" aria-label="Tắt host" (click)="stopHost()">Tắt</button>
            </div>
          </div>
        </section>
      }

      <section class="settings-group" aria-labelledby="local-title">
        <div>
          <h2 id="local-title">{{ host.inside ? 'Cửa sổ này' : 'Trình duyệt này' }}</h2>
          <p class="micro">Chỉ lưu ở đây. Cách giải mã và độ nét có hiệu lực từ lần mở máy sau.</p>
        </div>
        <div class="settings-rows">
          <div class="setting">
            <span class="setting-icon"><app-icon name="sun-moon" /></span>
            <div>
              <strong>Giao diện</strong>
              <p class="micro">Theo hệ thống thì đổi theo Windows hoặc điện thoại.</p>
            </div>
            <fieldset class="choice">
              <legend class="unseen">Giao diện</legend>
              @for (o of themes; track o.value) {
                <label>
                  <input
                    type="radio"
                    name="theme"
                    [checked]="prefs().theme === o.value"
                    (change)="setTheme(o.value)"
                  />
                  {{ o.text }}
                </label>
              }
            </fieldset>
          </div>

          <div class="setting">
            <span class="setting-icon"><app-icon name="monitor" /></span>
            <div>
              <strong>Giải mã hình bằng</strong>
              <p class="micro">{{ decoderNote() }}</p>
            </div>
            <fieldset class="choice">
              <legend class="unseen">Giải mã hình bằng</legend>
              @for (o of decoders; track o.value) {
                <label>
                  <input
                    type="radio"
                    name="decoder"
                    [checked]="prefs().decoder === o.value"
                    (change)="setPrefs({ decoder: o.value })"
                  />
                  {{ o.text }}
                </label>
              }
            </fieldset>
          </div>

          <div class="setting">
            <span class="setting-icon"><app-icon name="gauge" /></span>
            <div>
              <strong>Độ nét khi mở máy</strong>
              <p class="micro">Bạn vẫn đổi được khi đang xem.</p>
            </div>
            <select
              #preset
              class="setting-select"
              aria-label="Độ nét khi mở máy"
              (change)="setPrefs({ preset: +preset.value })"
            >
              @for (o of presets; track o.value) {
                <option [value]="o.value" [selected]="prefs().preset === o.value">
                  {{ o.text }}
                </option>
              }
            </select>
          </div>
        </div>
      </section>

      <section class="settings-group" aria-labelledby="account-title">
        <div>
          <h2 id="account-title">Mật khẩu</h2>
          <p class="micro">Đổi xong thì các thiết bị khác của bạn phải đăng nhập lại.</p>
        </div>
        <form class="panel stack" (submit)="changePassword($event)">
          <label class="field">
            Mật khẩu hiện tại
            <input name="current" type="password" autocomplete="current-password" required />
          </label>
          <label class="field">
            Mật khẩu mới
            <input
              name="next"
              type="password"
              autocomplete="new-password"
              minlength="10"
              maxlength="256"
              required
            />
          </label>
          <label class="field">
            Nhập lại mật khẩu mới
            <input name="again" type="password" autocomplete="new-password" required />
          </label>
          <p class="micro">Mật khẩu mới dài ít nhất 10 ký tự.</p>
          <div class="row">
            <button class="btn primary"><app-icon name="check" />Đổi mật khẩu</button>
          </div>
        </form>
      </section>
      <app-confirm />
    </main>
  `,
})
export class SettingsPage {
  protected readonly host = inject(HostWindow);
  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);
  protected readonly prefs = signal(loadPrefs());
  protected readonly error = signal('');
  protected readonly done = signal('');

  protected readonly themes: { value: Theme; text: string }[] = [
    { value: 'auto', text: 'Theo hệ thống' },
    { value: 'light', text: 'Sáng' },
    { value: 'dark', text: 'Tối' },
  ];
  protected readonly decoders = [
    { value: 'cpu', text: 'CPU và RAM', note: 'Để dành card đồ họa cho game.' },
    { value: 'gpu', text: 'Card đồ họa', note: 'Hợp với máy yếu hoặc điện thoại dùng pin.' },
  ] as const;
  protected readonly presets = [
    { value: 0, text: 'Tiết kiệm (360p, 30 FPS)' },
    { value: 1, text: 'HD (720p, 30 FPS)' },
    { value: 2, text: 'HD mượt (720p, 60 FPS)' },
    { value: 3, text: 'Full HD (1080p, 30 FPS)' },
    { value: 4, text: 'Full HD mượt (1080p, 60 FPS)' },
  ];

  protected readonly decoderNote = computed(
    () => this.decoders.find((o) => o.value === this.prefs().decoder)?.note ?? '',
  );

  constructor() {
    if (this.host.inside) this.host.send('state');
  }

  protected async stopHost(): Promise<void> {
    const title = 'Tắt host?';
    const body =
      'Người đang xem và macro đang chạy sẽ bị ngắt. Bật lại bằng nút trong cửa sổ này hoặc biểu tượng cạnh đồng hồ.';
    if (!(await this.confirm().ask(title, body, 'Tắt host'))) return;
    this.host.send('stop');
  }

  protected async changePassword(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const form = event.target as HTMLFormElement;
    const data = new FormData(form);
    const text = (name: string) => String(data.get(name));
    this.done.set('');
    this.error.set('');
    if (text('next') !== text('again')) {
      this.error.set('Hai lần nhập mật khẩu mới không giống nhau.');
      return;
    }
    try {
      await this.api.changePassword(text('current'), text('next'));
      form.reset();
      this.done.set('Đã đổi mật khẩu. Các thiết bị khác đã bị đăng xuất.');
    } catch (error) {
      const wrong = errorCode(error) === Code.FORBIDDEN;
      this.error.set(wrong ? 'Mật khẩu hiện tại không đúng.' : errorText(error));
    }
  }

  protected setTheme(theme: Theme): void {
    applyTheme(theme);
    this.setPrefs({ theme });
  }

  protected setPrefs(change: Partial<Prefs>): void {
    this.prefs.update((p) => ({ ...p, ...change }));
    const saved = savePrefs(this.prefs());
    this.done.set(saved ? 'Đã lưu trên trình duyệt này.' : '');
    this.error.set(saved ? '' : 'Trình duyệt này không cho trang web lưu cài đặt.');
  }
}
