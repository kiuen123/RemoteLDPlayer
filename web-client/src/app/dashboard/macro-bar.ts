import {
  Component,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { Api, type Instance, type Macro } from '../core/api';
import { errorText } from '../core/messages';
import { Confirm } from '../shared/confirm';
import { Hint, Icon } from '../shared/icon';
import { parseTimes } from './labels';

/** Runs one macro on all chosen instances, and stops macros. */
@Component({
  selector: 'app-macro-bar',
  imports: [Confirm, Hint, Icon],
  template: `
    <section class="panel macro-bar" aria-label="Macro nhiều máy">
      <button
        class="icon"
        [class.on]="chosen().length"
        [disabled]="disabled()"
        [appHint]="chosen().length ? 'Bỏ chọn tất cả' : 'Chọn mọi máy đang chạy'"
        (click)="chooseAll.emit(!chosen().length)"
      >
        <app-icon [name]="chosen().length ? 'x' : 'list-checks'" />
      </button>
      <p>
        <strong>{{
          chosen().length ? chosen().length + ' máy đã chọn' : 'Chưa chọn máy'
        }}</strong><br />
        <span class="micro">{{
          playing().length
            ? playing().length + ' máy đang chạy macro'
            : 'Không có macro nào đang chạy'
        }}</span>
      </p>
      <label class="field">
        Macro
        <select
          #choice
          [disabled]="disabled() || !options().length"
          (change)="name.set(choice.value)"
        >
          @for (m of options(); track m.name) {
            <option [value]="m.name" [selected]="m.name === current()">{{ m.name }}</option>
          } @empty {
            <option value="">{{ empty() }}</option>
          }
        </select>
      </label>
      <label class="field times">
        Số lần (0 là vô hạn)
        <input
          type="number"
          min="0"
          max="9999"
          step="1"
          inputmode="numeric"
          [value]="timesInput()"
          [disabled]="disabled()"
          (input)="timesInput.set(valueOf($event))"
        />
      </label>
      <button
        class="icon primary"
        [disabled]="disabled() || !current() || times() === null || busy()"
        [appHint]="'Chạy macro trên ' + chosen().length + ' máy'"
        (click)="run()"
      >
        <app-icon name="play" />
      </button>
      <button
        class="icon"
        [disabled]="disabled() || !stoppable().length || busy()"
        [appHint]="'Dừng macro trên ' + stoppable().length + ' máy'"
        (click)="stop()"
      >
        <app-icon name="square" />
      </button>
      <p class="message" role="status">{{ result() }}</p>
    </section>
    <app-confirm />
  `,
})
export class MacroBar {
  /** Every instance the user sees. */
  readonly instances = input.required<Instance[]>();
  /** The chosen ones among them, all running. */
  readonly chosen = input.required<Instance[]>();
  readonly disabled = input(false);
  readonly chooseAll = output<boolean>();
  readonly changed = output<void>();

  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);
  protected readonly name = signal('');
  protected readonly timesInput = signal('1');
  protected readonly times = computed(() => parseTimes(this.timesInput()));
  protected readonly busy = signal(false);
  protected readonly result = signal('');
  private readonly loadError = signal('');
  /** Recorded macros belong to an LDPlayer version, not to an instance. */
  private readonly macros = signal<ReadonlyMap<string, Macro[]>>(new Map());

  private readonly profiles = computed(() => [...new Set(this.chosen().map((i) => i.profile))], {
    equal: (a, b) => a.join() === b.join(),
  });
  /** Macros that every chosen instance has. */
  protected readonly options = computed(() => {
    const lists = this.profiles().map((p) => this.macros().get(p) ?? []);
    const [first = [], ...others] = lists;
    return first.filter((m) => others.every((list) => list.some((o) => o.name === m.name)));
  });
  protected readonly current = computed(() => {
    const names = this.options().map((m) => m.name);
    return names.includes(this.name()) ? this.name() : (names[0] ?? '');
  });
  protected readonly empty = computed(() => {
    if (!this.chosen().length) return 'Hãy chọn máy trước';
    if (this.loadError()) return this.loadError();
    if (this.profiles().some((p) => !this.macros().has(p))) return 'Đang tải';
    return this.profiles().length > 1
      ? 'LD9 và LD14 không có macro trùng tên'
      : 'Chưa ghi macro nào';
  });
  protected readonly playing = computed(() => this.instances().filter((i) => i.macro_name));
  protected readonly stoppable = computed(() =>
    this.chosen().length ? this.chosen().filter((i) => i.macro_name) : this.playing(),
  );

  constructor() {
    effect(() => {
      if (this.profiles().length) void this.load();
      else this.macros.set(new Map()); // the next choice shows what was recorded meanwhile
    });
  }

  private async load(): Promise<void> {
    this.loadError.set('');
    for (const profile of this.profiles()) {
      const sample = this.chosen().find((i) => i.profile === profile);
      if (!sample || this.macros().has(profile)) continue;
      try {
        const list = await this.api.macros(sample.id);
        this.macros.update((m) => new Map(m).set(profile, list));
      } catch (error) {
        this.loadError.set(`Chưa tải được macro. ${errorText(error)}`);
      }
    }
  }

  protected valueOf(event: Event): string {
    return (event.target as HTMLInputElement).value;
  }

  protected async run(): Promise<void> {
    const [name, targets, times] = [this.current(), this.chosen(), this.times()];
    if (times === null) return;
    const title = `Chạy ${name} trên ${targets.length} máy?`;
    const body =
      'Game ở mỗi máy phải đang ở đúng màn hình bắt đầu. Macro chạm theo tọa độ đã ghi, không nhìn màn hình.' +
      (times === 0
        ? ' Lặp vô hạn cho tới khi bạn hủy, mỗi lần bắt đầu ngay khi lần trước hết. Nếu một lần kết thúc sai màn hình, các lần sau sẽ chạm nhầm.'
        : times > 1
          ? ` Chạy ${times} lần liên tiếp, mỗi lần bắt đầu ngay khi lần trước hết. Nếu một lần kết thúc sai màn hình, các lần sau sẽ chạm nhầm.`
          : '');
    if (!(await this.confirm().ask(title, body, 'Chạy macro'))) return;
    await this.forEach(targets, 'Đã chạy', (i) => this.api.runMacro(i.id, name, times));
  }

  protected stop(): Promise<void> {
    return this.forEach(this.stoppable(), 'Đã dừng', (i) => this.api.stopMacro(i.id));
  }

  private async forEach(
    targets: Instance[],
    done: string,
    work: (i: Instance) => Promise<void>,
  ): Promise<void> {
    this.busy.set(true);
    this.result.set('');
    const outcomes = await Promise.allSettled(targets.map(work));
    const failed = outcomes.flatMap((o, n) =>
      o.status === 'rejected' ? [`${targets[n].name}: ${errorText(o.reason)}`] : [],
    );
    const ok = targets.length - failed.length;
    this.result.set([...(ok ? [`${done} trên ${ok} máy.`] : []), ...failed].join(' '));
    this.busy.set(false);
    this.changed.emit();
  }
}
