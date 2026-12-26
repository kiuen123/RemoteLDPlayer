import {
  Component,
  type ElementRef,
  afterRenderEffect,
  inject,
  input,
  signal,
  viewChild,
} from '@angular/core';
import { Router } from '@angular/router';
import { Api } from '../core/api';
import { Auth, pageAfterLogin } from '../core/auth';
import { errorCode, errorText } from '../core/messages';
import { Code } from '../core/protocol/codec';

@Component({
  selector: 'app-login',
  template: `
    <main class="login">
      <form class="panel stack" (submit)="submit($event)">
        <div>
          <h1>MyLDRemote</h1>
          <p>Xem và điều khiển các máy LDPlayer của bạn.</p>
        </div>
        <label class="field">
          Tên đăng nhập
          <input name="username" autocomplete="username" autocapitalize="none" required />
        </label>
        <label class="field">
          Mật khẩu
          <input name="password" type="password" autocomplete="current-password" required />
        </label>
        @if (needsTotp()) {
          <label class="field">
            Mã xác thực
            <input
              #totp
              name="totp"
              inputmode="numeric"
              autocomplete="one-time-code"
              pattern="[0-9]{6}"
              maxlength="6"
              required
              aria-describedby="totp-hint"
            />
          </label>
          <p id="totp-hint" class="micro">Nhập 6 số đang hiện trong ứng dụng xác thực.</p>
        }
        <label class="check">
          <input name="remember" type="checkbox" checked aria-describedby="remember-hint" />
          Ghi nhớ đăng nhập trong 30 ngày
        </label>
        <p id="remember-hint" class="micro">Bỏ chọn nếu đây là máy dùng chung.</p>
        <p class="message" role="alert">{{ error() }}</p>
        <button class="btn primary" [disabled]="busy()">Đăng nhập</button>
      </form>
    </main>
  `,
})
export class Login {
  /** Page to open after signing in, from the query string. */
  readonly next = input<string>();

  protected readonly needsTotp = signal(false);
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  private readonly totp = viewChild<ElementRef<HTMLInputElement>>('totp');
  private readonly api = inject(Api);
  private readonly auth = inject(Auth);
  private readonly router = inject(Router);

  constructor() {
    afterRenderEffect(() => this.totp()?.nativeElement.focus());
  }

  protected async submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const data = new FormData(event.target as HTMLFormElement);
    const value = (name: string) => String(data.get(name) ?? '');
    this.busy.set(true);
    this.error.set('');
    try {
      const { user } = await this.api.login(
        value('username').trim(),
        value('password'),
        value('totp'),
        data.has('remember'),
      );
      this.auth.user.set(user);
      await this.router.navigateByUrl(pageAfterLogin(this.next()));
    } catch (error) {
      const code = errorCode(error);
      if (code === Code.TOTP_REQUIRED) this.needsTotp.set(true);
      else if (code !== Code.UNAUTHORIZED) this.error.set(errorText(error));
      else if (this.needsTotp()) this.error.set('Tên đăng nhập, mật khẩu hoặc mã chưa đúng.');
      else this.error.set('Tên đăng nhập hoặc mật khẩu chưa đúng.');
    } finally {
      this.busy.set(false);
    }
  }
}
