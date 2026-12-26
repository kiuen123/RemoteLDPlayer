import { Component, computed, inject, signal, viewChild } from '@angular/core';
import { Api, type Instance, type User } from '../core/api';
import { errorText } from '../core/messages';
import { Confirm } from '../shared/confirm';
import { Hint, Icon } from '../shared/icon';
import { InstancePicker } from '../shared/instance-picker';

const ROLE_TEXT = { admin: 'Quản trị', operator: 'Điều khiển', viewer: 'Chỉ xem' } as const;

const chosenInstances = (event: SubmitEvent) => {
  event.preventDefault();
  const form = event.target as HTMLFormElement;
  const data = new FormData(form);
  return { form, data, instances: data.getAll('instances').map(String) };
};

@Component({
  selector: 'app-users',
  imports: [Confirm, InstancePicker, Hint, Icon],
  template: `
    <main class="page">
      <h1>Người dùng</h1>
      <p class="message" role="alert">{{ error() }}</p>
      <p class="message" role="status">{{ done() }}</p>

      <div class="table-box">
        <table>
          <thead>
            <tr>
              <th scope="col">Tên</th>
              <th scope="col">Vai trò</th>
              <th scope="col">Máy được phép dùng</th>
              <th scope="col">Thao tác</th>
            </tr>
          </thead>
          <tbody>
            @for (u of users(); track u.id) {
              <tr>
                <td>{{ u.username }}</td>
                <td>{{ roleText[u.role] }}</td>
                <td>{{ names(u) }}</td>
                <td>
                  @if (u.role !== 'admin') {
                    <div class="row">
                      <button
                        class="icon"
                        [appHint]="'Gán máy cho ' + u.username"
                        (click)="editing.set(u)"
                      >
                        <app-icon name="monitor-check" />
                      </button>
                      <button class="icon" [appHint]="'Xóa ' + u.username" (click)="remove(u)">
                        <app-icon name="trash-2" />
                      </button>
                    </div>
                  }
                </td>
              </tr>
            }
          </tbody>
        </table>
      </div>

      @for (u of editing() ? [editing()!] : []; track u.id) {
        <form class="panel stack" (submit)="assign($event, u)">
          <h2>Gán máy cho {{ u.username }}</h2>
          <app-instance-picker [instances]="instances()" [chosen]="u.instances" />
          <div class="row">
            <button class="icon primary" appHint="Lưu danh sách máy">
              <app-icon name="check" />
            </button>
            <button class="icon" type="button" appHint="Bỏ thay đổi" (click)="editing.set(null)">
              <app-icon name="x" />
            </button>
          </div>
        </form>
      }

      <form class="panel stack" (submit)="create($event)">
        <h2>Tạo người dùng</h2>
        <div class="filters">
          <label class="field">
            Tên đăng nhập
            <input name="username" autocomplete="off" autocapitalize="none" required />
          </label>
          <label class="field">
            Mật khẩu
            <input name="password" type="password" autocomplete="new-password" required />
          </label>
          <label class="field">
            Vai trò
            <select name="role">
              <option value="operator">Điều khiển</option>
              <option value="viewer">Chỉ xem</option>
            </select>
          </label>
        </div>
        <p class="micro">
          Vai trò Điều khiển được bật, tắt, điều khiển máy đã gán và chạy macro ngay, không cần xin.
          Vai trò Chỉ xem chỉ xem hình.
        </p>
        <app-instance-picker [instances]="instances()" />
        <div class="row">
          <button class="btn primary"><app-icon name="user-plus" />Tạo người dùng</button>
        </div>
      </form>
      <app-confirm />
    </main>
  `,
})
export class Users {
  protected readonly roleText = ROLE_TEXT;
  protected readonly users = signal<User[]>([]);
  protected readonly instances = signal<Instance[]>([]);
  protected readonly editing = signal<User | null>(null);
  protected readonly error = signal('');
  protected readonly done = signal('');
  private readonly nameOf = computed(() => new Map(this.instances().map((i) => [i.id, i.name])));
  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);

  constructor() {
    void this.attempt(async () => this.instances.set(await this.api.instances()));
    void this.attempt(() => this.load());
  }

  protected names(u: User): string {
    if (u.role === 'admin') return 'Tất cả';
    return u.instances.map((id) => this.nameOf().get(id) ?? id).join(', ') || 'Chưa gán máy nào';
  }

  protected create(event: SubmitEvent): Promise<void> {
    const { form, data, instances } = chosenInstances(event);
    const username = String(data.get('username')).trim();
    return this.attempt(async () => {
      await this.api.createUser({
        username,
        password: String(data.get('password')),
        role: data.get('role') === 'viewer' ? 'viewer' : 'operator',
        instances,
      });
      form.reset();
      this.done.set(`Đã tạo ${username}.`);
      await this.load();
    });
  }

  protected assign(event: SubmitEvent, user: User): Promise<void> {
    const { instances } = chosenInstances(event);
    return this.attempt(async () => {
      await this.api.assignInstances(user.id, instances);
      this.editing.set(null);
      this.done.set(`Đã lưu danh sách máy của ${user.username}.`);
      await this.load();
    });
  }

  protected async remove(user: User): Promise<void> {
    const body = 'Người này sẽ không đăng nhập được nữa. Không thể khôi phục tài khoản đã xóa.';
    if (!(await this.confirm().ask(`Xóa ${user.username}?`, body, 'Xóa người dùng'))) return;
    await this.attempt(async () => {
      await this.api.deleteUser(user.id);
      this.editing.set(null);
      this.done.set(`Đã xóa ${user.username}.`);
      await this.load();
    });
  }

  private async load(): Promise<void> {
    this.users.set(await this.api.users());
  }

  private async attempt(work: () => Promise<void>): Promise<void> {
    this.error.set('');
    this.done.set('');
    try {
      await work();
    } catch (error) {
      this.error.set(errorText(error));
    }
  }
}
