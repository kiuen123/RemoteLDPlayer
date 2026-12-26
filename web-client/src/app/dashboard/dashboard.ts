import {
  Component,
  DestroyRef,
  type ElementRef,
  afterNextRender,
  afterRenderEffect,
  computed,
  inject,
  signal,
  viewChild,
  viewChildren,
} from '@angular/core';
import { RouterLink } from '@angular/router';
import { Api, type Groups, type Instance, type InstanceCommand } from '../core/api';
import { Auth } from '../core/auth';
import { errorText, hostIsOff } from '../core/messages';
import { pollWhileVisible } from '../core/poll';
import { loadPrefs, savePrefs } from '../core/prefs';
import { pictureWay } from '../viewer/picture-way';
import { Confirm } from '../shared/confirm';
import { Hint, Icon } from '../shared/icon';
import { PROFILE_TEXT, STATE_TEXT, plain } from './labels';
import { LivePicture } from './live-picture';
import { MacroBar } from './macro-bar';
import { NotificationList } from './notification-list';
import { Thumbnail } from './thumbnail';

const REFRESH_MS = 3000;
const COLUMN_CHOICES = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
const GROUPS: { id: string; text: string; has: (i: Instance) => boolean }[] = [
  { id: '', text: 'Tất cả', has: () => true },
  { id: 'running', text: 'Đang chạy', has: (i) => i.state === 'running' },
  { id: 'opening', text: 'Đang mở', has: (i) => i.state === 'starting' || i.state === 'queued' },
  { id: 'stopped', text: 'Đã tắt', has: (i) => i.state === 'stopped' },
  { id: 'notified', text: 'Có thông báo', has: (i) => !!i.notifications },
];

function toggled(ids: ReadonlySet<string>, id: string): ReadonlySet<string> {
  const next = new Set(ids);
  if (!next.delete(id)) next.add(id);
  return next;
}

@Component({
  selector: 'app-dashboard',
  imports: [RouterLink, Thumbnail, LivePicture, Confirm, MacroBar, NotificationList, Hint, Icon],
  template: `
    <main class="page">
      <h1 class="unseen">Máy ảo</h1>

      <div class="filters" role="search">
        <div class="segments" role="group" aria-label="Trạng thái">
          @for (g of groups(); track g.id) {
            <button [attr.aria-pressed]="group() === g.id" (click)="group.set(g.id)">
              {{ g.text }} <strong>{{ g.count }}</strong>
            </button>
          }
        </div>
        <label class="field">
          Phiên bản
          <select [value]="profile()" (change)="profile.set(valueOf($event))">
            <option value="">Tất cả</option>
            <option value="ld9">LD9</option>
            <option value="ld14">LD14</option>
          </select>
        </label>
        <label class="field">
          Tìm theo tên
          <input type="search" [value]="search()" (input)="search.set(valueOf($event))" />
        </label>
        <label class="field">
          Số máy mỗi hàng
          <select (change)="setColumns(valueOf($event))">
            <option [value]="0" [selected]="!columns()">Tự động</option>
            @for (n of columnChoices; track n) {
              <option [value]="n" [selected]="columns() === n">{{ n }}</option>
            }
          </select>
        </label>
        <a class="icon" routerLink="/groups" appHint="Chia nhóm máy">
          <app-icon name="folder-cog" />
        </a>
      </div>

      @if (auth.canOperate() && instances(); as all) {
        <app-macro-bar
          [instances]="all"
          [chosen]="chosen()"
          [disabled]="hostOff()"
          (chooseAll)="chooseAll($event)"
          (changed)="refresh()"
        />
      }

      <p class="message" role="alert">{{ error() }}</p>

      @for (section of sections(); track section.name) {
        @if (section.name) {
          <div class="heading group">
            <button
              class="icon"
              [attr.aria-expanded]="!isClosed(section.name)"
              [disabled]="!!search().trim()"
              [appHint]="(isClosed(section.name) ? 'Mở nhóm ' : 'Đóng nhóm ') + section.name"
              (click)="toggleClosed(section.name)"
            >
              <app-icon [name]="isClosed(section.name) ? 'chevron-right' : 'chevron-down'" />
            </button>
            @if (auth.canOperate()) {
              <button
                class="icon"
                [class.on]="allChosen(section.instances)"
                [disabled]="!running(section.instances).length"
                [appHint]="
                  (allChosen(section.instances) ? 'Bỏ chọn nhóm ' : 'Chọn nhóm ') + section.name
                "
                (click)="toggleAll(section.instances)"
              >
                <app-icon [name]="allChosen(section.instances) ? 'x' : 'list-checks'" />
              </button>
            }
            <h2>{{ section.name }}</h2>
            <span class="micro"
              >{{ running(section.instances).length }}/{{ section.instances.length }} máy đang
              chạy{{ notes(section) }}</span
            >
          </div>
        }
        @if (!isClosed(section.name)) {
          <ul
            class="grid"
            [class.fixed]="columns() > 0"
            [class.many]="columns() > 1"
            [style.--columns]="columns() > 0 ? columns() : null"
          >
            @for (i of section.instances; track i.id) {
              <li #cardEl class="card" [class.chosen]="isChosen(i)" [attr.data-id]="i.id">
                <div class="shot">
                  @if (hostOff()) {
                    <app-thumbnail [instanceId]="i.id" [running]="false" [off]="true" />
                  } @else if (controls(i)) {
                    @if (canShowLive(i.id)) {
                      <app-live-picture
                        #live
                        [instanceId]="i.id"
                        [control]="true"
                        [label]="'Điều khiển ' + i.name + '. Ctrl+Alt+Q đưa bàn phím ra khỏi hình.'"
                      />
                      <p class="message micro" role="status">{{ live.notice() }}</p>
                    } @else {
                      <app-thumbnail [instanceId]="i.id" [running]="true" />
                    }
                  } @else if (i.state === 'running') {
                    <a [routerLink]="['/view', i.id]" [appHint]="'Xem ' + i.name">
                      @if (i.macro_name && canShowLive(i.id)) {
                        <app-live-picture [instanceId]="i.id" />
                      } @else {
                        <app-thumbnail [instanceId]="i.id" [running]="true" />
                      }
                    </a>
                    @if (auth.canOperate()) {
                      <label>
                        <input
                          type="checkbox"
                          [appHint]="'Chọn ' + i.name"
                          [checked]="isChosen(i)"
                          (change)="toggle(i)"
                        />
                      </label>
                    }
                  } @else {
                    <app-thumbnail [instanceId]="i.id" [running]="false" />
                  }
                  @if (hostOff() || controls(i)) {
                    <!-- Nothing may cover the picture that is touched. -->
                  } @else if (i.notifications && auth.canOperate()) {
                    <button
                      class="bell"
                      [appHint]="i.notifications + ' thông báo trên ' + i.name"
                      (click)="notices.open(i)"
                    >
                      <app-icon name="bell" />{{ i.notifications }}
                    </button>
                  } @else if (i.notifications) {
                    <span class="bell" role="img" [appHint]="i.notifications + ' thông báo'">
                      <app-icon name="bell" />{{ i.notifications }}
                    </span>
                  }
                </div>
                <div class="about">
                  <h3 [title]="i.name">{{ i.name }}</h3>
                  <p class="micro">
                    {{ stateText[i.state] }} · {{ profileText[i.profile] }} số {{ i.index }}
                  </p>
                  <p class="micro" [class.busy]="i.macro_name">{{ use(i) }}</p>
                </div>
                @if (auth.canOperate()) {
                  <div class="row">
                    @if (i.state === 'stopped') {
                      <button
                        class="icon"
                        [disabled]="hostOff() || busy().has(i.id)"
                        [appHint]="'Khởi động ' + i.name"
                        (click)="run(i, 'launch')"
                      >
                        <app-icon name="power" />
                      </button>
                    } @else {
                      @if (i.state === 'running') {
                        <button
                          class="icon mode"
                          [class.on]="controls(i)"
                          [disabled]="hostOff() || !canDecode"
                          [appHint]="modeHint(i)"
                          (click)="toggleControl(i)"
                        >
                          <app-icon [name]="controls(i) ? 'mouse' : 'eye'" />
                        </button>
                      }
                      @if (i.macro_name) {
                        <button
                          class="icon"
                          [disabled]="hostOff() || busy().has(i.id)"
                          [appHint]="'Hủy macro trên ' + i.name"
                          (click)="stopMacro(i)"
                        >
                          <app-icon name="square" />
                        </button>
                      }
                      @if (i.state === 'running') {
                        <button
                          class="icon"
                          [disabled]="hostOff() || busy().has(i.id)"
                          [appHint]="'Khởi động lại ' + i.name"
                          (click)="run(i, 'reboot')"
                        >
                          <app-icon name="rotate-cw" />
                        </button>
                      }
                      <button
                        class="icon"
                        [disabled]="hostOff() || busy().has(i.id)"
                        [appHint]="'Tắt ' + i.name"
                        (click)="run(i, 'quit')"
                      >
                        <app-icon name="power-off" />
                      </button>
                    }
                  </div>
                }
              </li>
            }
          </ul>
        }
      }
      @if (instances() && !shown().length) {
        <p>
          {{
            instances()!.length
              ? 'Không có máy nào khớp. Hãy đổi bộ lọc hoặc tên cần tìm.'
              : 'Tài khoản này chưa được gán máy nào. Hãy nhờ quản trị viên gán máy.'
          }}
        </p>
      } @else if (!instances() && !error()) {
        <p role="status">Đang tải danh sách máy.</p>
      }
      <app-confirm />
      <app-notification-list #notices />
    </main>
  `,
})
export class Dashboard {
  protected readonly auth = inject(Auth);
  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);

  private readonly initialPrefs = loadPrefs();
  private readonly cardEls = viewChildren<ElementRef<HTMLElement>>('cardEl');
  private readonly pageVisible = signal(!document.hidden);
  private readonly visibleCards = signal<ReadonlySet<string>>(new Set());
  private observer: IntersectionObserver | null = null;
  private readonly observed = new Set<HTMLElement>();
  protected readonly columnChoices = COLUMN_CHOICES;
  protected readonly stateText = STATE_TEXT;
  protected readonly profileText = PROFILE_TEXT;
  protected readonly instances = signal<Instance[] | null>(null);
  private readonly groupData = signal<Groups | null>(null);
  protected readonly search = signal('');
  protected readonly profile = signal('');
  protected readonly group = signal('');
  protected readonly columns = signal(this.initialPrefs.columns);
  private readonly closedGroups = signal<string[]>(this.initialPrefs.closedGroups);
  protected readonly busy = signal<ReadonlySet<string>>(new Set());
  private readonly chosenIds = signal<ReadonlySet<string>>(new Set());
  /** Cards in control mode. Not saved: every visit starts with looking only. */
  private readonly controlIds = signal<ReadonlySet<string>>(new Set());
  protected readonly canDecode = !!pictureWay();
  private readonly loadError = signal('');
  private readonly commandError = signal('');
  protected readonly hostOff = signal(false);
  protected readonly error = computed(() => this.commandError() || this.loadError());

  private readonly matching = computed(() => {
    const words = plain(this.search().trim());
    return (this.instances() ?? []).filter(
      (i) => (!this.profile() || i.profile === this.profile()) && plain(i.name).includes(words),
    );
  });
  protected readonly groups = computed(() =>
    GROUPS.map((g) => ({
      ...g,
      count: this.matching().filter(g.has).length,
    })),
  );
  protected readonly shown = computed(() => {
    return this.matching().filter(GROUPS.find((g) => g.id === this.group())!.has);
  });
  /** What is shown, by group. Without groups it is one section that has no name. */
  protected readonly sections = computed(() => {
    const data = this.groupData();
    const groups = (data?.source === 'own' ? data.own : data?.ldmulti) ?? [];
    const rest = new Map(this.shown().map((i) => [i.id, i]));
    const named = groups.map(({ name, instances }) => ({
      name,
      instances: instances.flatMap((id) => {
        const i = rest.get(id);
        rest.delete(id);
        return i ? [i] : [];
      }),
    }));
    const others = { name: groups.length ? 'Chưa có nhóm' : '', instances: [...rest.values()] };
    return [...named, others].filter((s) => s.instances.length);
  });
  /** An instance that stops running is no longer chosen. A filter only hides it. */
  protected readonly chosen = computed(() =>
    (this.instances() ?? []).filter((i) => i.state === 'running' && this.chosenIds().has(i.id)),
  );

  constructor() {
    const onVisibility = () => this.pageVisible.set(!document.hidden);
    document.addEventListener('visibilitychange', onVisibility);
    const destroyRef = inject(DestroyRef);
    afterNextRender(() => {
      this.observer = new IntersectionObserver((entries) => {
        this.visibleCards.update((prev) => {
          const next = new Set(prev);
          for (const entry of entries) {
            const id = (entry.target as HTMLElement).dataset['id'];
            if (!id) continue;
            if (entry.isIntersecting) next.add(id);
            else next.delete(id);
          }
          return next;
        });
      });
      this.syncObserved();
    });
    afterRenderEffect(() => {
      this.cardEls();
      if (this.observer) this.syncObserved();
    });
    destroyRef.onDestroy(() => {
      document.removeEventListener('visibilitychange', onVisibility);
      this.observer?.disconnect();
    });
  }

  private syncObserved(): void {
    const observer = this.observer;
    if (!observer) return;
    const current = new Set(this.cardEls().map((r) => r.nativeElement));
    for (const el of this.observed) {
      if (!current.has(el)) {
        observer.unobserve(el);
        this.observed.delete(el);
        const id = el.dataset['id'];
        if (id) {
          this.visibleCards.update((prev) => {
            if (!prev.has(id)) return prev;
            const next = new Set(prev);
            next.delete(id);
            return next;
          });
        }
      }
    }
    for (const el of current) {
      if (!this.observed.has(el)) {
        observer.observe(el);
        this.observed.add(el);
      }
    }
  }

  protected canShowLive(id: string): boolean {
    return this.pageVisible() && this.visibleCards().has(id);
  }

  protected readonly refresh = pollWhileVisible(async () => {
    const [instances, groups] = await Promise.allSettled([this.api.instances(), this.api.groups()]);
    // Together, so the list does not jump. Without an answer the last groups stay.
    if (groups.status === 'fulfilled') this.groupData.set(groups.value);
    if (instances.status === 'fulfilled') {
      this.instances.set(instances.value);
      const running = new Set(
        instances.value.filter((i) => i.state === 'running').map((i) => i.id),
      );
      this.chosenIds.update((ids) => {
        if ([...ids].every((id) => running.has(id))) return ids;
        return new Set([...ids].filter((id) => running.has(id)));
      });
      this.hostOff.set(false);
    } else if (hostIsOff(instances.reason)) {
      this.hostOff.set(true);
    }
    this.loadError.set(
      instances.status === 'rejected'
        ? hostIsOff(instances.reason)
          ? 'Host đang tắt. Danh sách tự cập nhật khi host bật lại.'
          : `Chưa cập nhật được danh sách máy. ${errorText(instances.reason)}`
        : '',
    );
  }, REFRESH_MS);

  protected valueOf(event: Event): string {
    return (event.target as HTMLInputElement | HTMLSelectElement).value;
  }

  protected setColumns(raw: string): void {
    const parsed = Number(raw);
    const columns = Number.isInteger(parsed) && parsed >= 1 && parsed <= 10 ? parsed : 0;
    this.columns.set(columns);
    savePrefs({ ...loadPrefs(), columns, closedGroups: this.closedGroups() });
  }

  protected isClosed(name: string): boolean {
    if (!name || this.search().trim()) return false;
    return this.closedGroups().includes(name);
  }

  protected toggleClosed(name: string): void {
    if (!name || this.search().trim()) return;
    const current = this.closedGroups();
    const next = current.includes(name) ? current.filter((n) => n !== name) : [...current, name];
    this.closedGroups.set(next);
    savePrefs({ ...loadPrefs(), columns: this.columns(), closedGroups: next });
  }

  protected notes({ name, instances }: { name: string; instances: Instance[] }): string {
    const notifications = instances.reduce((sum, i) => sum + (i.notifications ?? 0), 0);
    // Closing a group keeps its choice, so the heading has to say so.
    const chosen = this.isClosed(name) ? instances.filter((i) => this.isChosen(i)).length : 0;
    return (
      (notifications ? `, ${notifications} thông báo` : '') + (chosen ? `, ${chosen} đã chọn` : '')
    );
  }

  protected use(i: Instance): string {
    if (i.macro_name) {
      if (i.macro_times === 0) return `Macro ${i.macro_lap ?? 1}/∞: ${i.macro_name}`;
      return i.macro_times && i.macro_times > 1
        ? `Macro ${i.macro_lap ?? 1}/${i.macro_times}: ${i.macro_name}` // long names are cut off
        : `Macro: ${i.macro_name}`;
    }
    const people = [
      i.lease_user && `${i.lease_user} đang điều khiển`,
      i.viewers && `${i.viewers} người xem`,
    ];
    return people.filter(Boolean).join(', ') || 'Chưa có ai dùng';
  }

  protected controls(i: Instance): boolean {
    return i.state === 'running' && this.controlIds().has(i.id);
  }

  protected modeHint(i: Instance): string {
    if (!this.canDecode) return 'Trình duyệt này không giải mã được hình nên không điều khiển được';
    return this.controls(i)
      ? `Đang điều khiển ${i.name}, bấm để chỉ xem`
      : `Đang chỉ xem ${i.name}, bấm để điều khiển`;
  }

  protected toggleControl(i: Instance): void {
    this.controlIds.update((ids) => toggled(ids, i.id));
  }

  protected isChosen(i: Instance): boolean {
    return i.state === 'running' && this.chosenIds().has(i.id);
  }

  protected toggle(i: Instance): void {
    this.chosenIds.update((ids) => toggled(ids, i.id));
  }

  /** "All" means what the filter shows and what is open, so nothing out of sight gets a macro. */
  protected chooseAll(all: boolean): void {
    if (!all) {
      this.chosenIds.set(new Set());
      return;
    }
    const visible = this.sections()
      .filter((s) => !this.isClosed(s.name))
      .flatMap((s) => s.instances);
    this.chosenIds.set(new Set(this.running(visible).map((i) => i.id)));
  }

  protected running(instances: Instance[]): Instance[] {
    return instances.filter((i) => i.state === 'running');
  }

  protected allChosen(instances: Instance[]): boolean {
    const running = this.running(instances);
    return running.length > 0 && running.every((i) => this.isChosen(i));
  }

  protected toggleAll(instances: Instance[]): void {
    const [add, running] = [!this.allChosen(instances), this.running(instances)];
    this.chosenIds.update((ids) => {
      const next = new Set(ids);
      for (const { id } of running) {
        if (add) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  }

  protected async run(i: Instance, command: InstanceCommand): Promise<void> {
    if (command !== 'launch') {
      const [title, action] =
        command === 'quit'
          ? [`Tắt ${i.name}?`, 'Tắt máy']
          : [`Khởi động lại ${i.name}?`, 'Khởi động lại'];
      const body = 'Ứng dụng đang mở trong máy này sẽ bị đóng.';
      if (!(await this.confirm().ask(title, body, action))) return;
    }
    this.commandError.set('');
    this.busy.update((b) => new Set(b).add(i.id));
    try {
      await this.api.command(i.id, command);
    } catch (error) {
      this.commandError.set(`${i.name}: ${errorText(error)}`);
    }
    this.busy.update((b) => new Set([...b].filter((id) => id !== i.id)));
    this.refresh();
  }

  protected async stopMacro(i: Instance): Promise<void> {
    this.commandError.set('');
    this.busy.update((b) => new Set(b).add(i.id));
    try {
      await this.api.stopMacro(i.id);
    } catch (error) {
      this.commandError.set(`${i.name}: ${errorText(error)}`);
    }
    this.busy.update((b) => new Set([...b].filter((id) => id !== i.id)));
    this.refresh();
  }
}
