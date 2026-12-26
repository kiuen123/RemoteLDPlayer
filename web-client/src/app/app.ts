import { Component, computed, inject, signal } from '@angular/core';
import { Router, RouterLink, RouterLinkActive, RouterOutlet } from '@angular/router';
import { Api } from './core/api';
import { Auth } from './core/auth';
import { Usage } from './dashboard/usage';
import { Hint, Icon } from './shared/icon';

const LINKS = [
  { path: '/', text: 'Máy ảo', icon: 'layout-grid', admin: false },
  { path: '/admin/users', text: 'Người dùng', icon: 'users', admin: true },
  { path: '/admin/sessions', text: 'Phiên', icon: 'activity', admin: true },
  { path: '/admin/audit', text: 'Nhật ký', icon: 'scroll-text', admin: true },
  { path: '/settings', text: 'Cài đặt', icon: 'settings', admin: false },
];

@Component({
  imports: [RouterOutlet, RouterLink, RouterLinkActive, Usage, Icon, Hint],
  selector: 'app-root',
  template: `
    <div [class.shell]="auth.user()">
      @if (auth.user(); as user) {
        <header class="rail">
          <strong class="brand">MyLDRemote</strong>
          <nav aria-label="Chính">
            @for (link of links(); track link.path) {
              <a
                [routerLink]="link.path"
                routerLinkActive="current"
                ariaCurrentWhenActive="page"
                [routerLinkActiveOptions]="{ exact: true }"
                ><app-icon [name]="link.icon" />{{ link.text }}</a
              >
            }
          </nav>
          <app-usage />
          <div class="who">
            <span [title]="user.username">{{ user.username }}</span>
            <button class="icon" appHint="Đăng xuất" (click)="logout()">
              <app-icon name="log-out" />
            </button>
          </div>
          @if (logoutFailed()) {
            <p role="alert">Chưa đăng xuất được. Hãy thử lại.</p>
          }
        </header>
      }
      <router-outlet />
    </div>
  `,
})
export class App {
  protected readonly auth = inject(Auth);
  protected readonly logoutFailed = signal(false);
  protected readonly links = computed(() => LINKS.filter((l) => !l.admin || this.auth.isAdmin()));
  private readonly api = inject(Api);
  private readonly router = inject(Router);

  protected async logout(): Promise<void> {
    this.logoutFailed.set(false);
    try {
      await this.api.logout();
    } catch {
      this.logoutFailed.set(!!this.auth.user());
      return;
    }
    this.auth.user.set(null);
    await this.router.navigateByUrl('/login');
  }
}
