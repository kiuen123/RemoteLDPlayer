import { Component, computed, inject, signal, viewChild } from '@angular/core';
import { RouterLink } from '@angular/router';
import { Api, type Group, type Groups, type Instance } from '../core/api';
import { errorText } from '../core/messages';
import { Confirm } from '../shared/confirm';
import { Hint, Icon } from '../shared/icon';

/** Where the groups come from, and an editor for the user's own. Every change is saved at once. */
@Component({
  selector: 'app-groups',
  imports: [RouterLink, Confirm, Hint, Icon],
  template: `
    <main class="page narrow">
      <div class="heading">
        <a class="icon" routerLink="/" appHint="Về danh sách máy">
          <app-icon name="arrow-left" />
        </a>
        <h1>Nhóm máy</h1>
      </div>
      <p class="message" role="alert">{{ error() }}</p>
      <p class="message" role="status">{{ done() }}</p>

      @if (groups(); as g) {
        <section class="panel stack">
          <fieldset>
            <legend>Chia nhóm theo</legend>
            <label class="option">
              <input
                type="radio"
                name="source"
                [checked]="g.source === 'ldmulti'"
                (change)="save({ source: 'ldmulti' })"
              />
              <span
                >LDMultiPlayer<br /><span class="micro">{{
                  g.ldmulti
                    ? 'Tự cập nhật khi bạn đổi nhóm trong LDMultiPlayer.'
                    : 'Không tìm thấy nhóm của LDMultiPlayer trên máy chủ.'
                }}</span></span
              >
            </label>
            <label class="option">
              <input
                type="radio"
                name="source"
                [checked]="g.source === 'own'"
                (change)="save({ source: 'own' })"
              />
              <span
                >Tự chia nhóm<br /><span class="micro"
                  >Chỉ bạn thấy cách chia này, LDMultiPlayer không bị đổi.</span
                ></span
              >
            </label>
          </fieldset>
        </section>

        @if (g.source === 'own') {
          <section class="panel stack" aria-labelledby="names-title">
            <h2 id="names-title">Nhóm của bạn</h2>
            <ul class="stack">
              @for (group of g.own; track group.name) {
                <li class="send">
                  <input
                    #name
                    class="grow"
                    maxlength="40"
                    [attr.aria-label]="'Tên nhóm ' + group.name"
                    [value]="group.name"
                    (change)="rename(group, name)"
                  />
                  <button class="icon" [appHint]="'Xóa nhóm ' + group.name" (click)="remove(group)">
                    <app-icon name="trash-2" />
                  </button>
                </li>
              } @empty {
                <li>Chưa có nhóm nào.</li>
              }
            </ul>
            <form class="send" (submit)="add($event, added)">
              <label class="field">
                Tên nhóm mới
                <input #added maxlength="40" autocomplete="off" required />
              </label>
              <button class="icon primary" appHint="Thêm nhóm">
                <app-icon name="folder-plus" />
              </button>
              @if (g.ldmulti?.length) {
                <button
                  class="icon"
                  type="button"
                  appHint="Chép nhóm từ LDMultiPlayer"
                  (click)="copy(g.ldmulti!)"
                >
                  <app-icon name="copy" />
                </button>
              }
            </form>
          </section>

          @if (g.own.length) {
            <section class="panel stack" aria-labelledby="members-title">
              <h2 id="members-title">Máy thuộc nhóm nào</h2>
              <div class="members">
                @for (i of instances(); track i.id) {
                  <label class="field">
                    {{ i.name }}
                    <select #choice (change)="move(i, choice.value)">
                      <option value="" [selected]="!groupOf().has(i.id)">Chưa có nhóm</option>
                      @for (group of g.own; track group.name) {
                        <option
                          [value]="group.name"
                          [selected]="groupOf().get(i.id) === group.name"
                        >
                          {{ group.name }}
                        </option>
                      }
                    </select>
                  </label>
                }
              </div>
            </section>
          }
        }
      }
      <app-confirm />
    </main>
  `,
})
export class GroupsPage {
  private readonly api = inject(Api);
  private readonly confirm = viewChild.required(Confirm);
  protected readonly groups = signal<Groups | null>(null);
  protected readonly instances = signal<Instance[]>([]);
  protected readonly error = signal('');
  protected readonly done = signal('');
  protected readonly groupOf = computed(
    () =>
      new Map(this.groups()?.own.flatMap((g) => g.instances.map((id) => [id, g.name] as const))),
  );
  private saves = 0;

  constructor() {
    Promise.all([this.api.groups(), this.api.instances()]).then(
      ([groups, instances]) => {
        this.instances.set(instances);
        this.groups.set(groups);
      },
      (error) => this.error.set(`Chưa tải được nhóm máy. ${errorText(error)}`),
    );
  }

  protected add(event: SubmitEvent, field: HTMLInputElement): void {
    event.preventDefault();
    const name = field.value.trim();
    if (!this.free(name)) return;
    field.value = '';
    void this.save({ own: [...this.own(), { name, instances: [] }] });
  }

  protected rename(group: Group, field: HTMLInputElement): void {
    const name = field.value.trim();
    if (name === group.name || !this.free(name)) {
      field.value = group.name;
      return;
    }
    void this.save({ own: this.own().map((g) => (g.name === group.name ? { ...g, name } : g)) });
  }

  protected async remove(group: Group): Promise<void> {
    const body = 'Các máy trong nhóm vẫn còn, chỉ không thuộc nhóm nào.';
    if (!(await this.confirm().ask(`Xóa nhóm ${group.name}?`, body, 'Xóa nhóm'))) return;
    await this.save({ own: this.own().filter((g) => g.name !== group.name) });
  }

  protected async copy(from: Group[]): Promise<void> {
    if (this.own().length) {
      const body = 'Nhóm bạn đang tự chia sẽ được thay bằng nhóm của LDMultiPlayer.';
      if (!(await this.confirm().ask('Chép nhóm từ LDMultiPlayer?', body, 'Chép nhóm'))) return;
    }
    await this.save({ own: from });
  }

  protected move(instance: Instance, name: string): void {
    const own = this.own().map((g) => {
      const others = g.instances.filter((id) => id !== instance.id);
      return { ...g, instances: g.name === name ? [...others, instance.id] : others };
    });
    void this.save({ own });
  }

  protected async save(change: Partial<Pick<Groups, 'source' | 'own'>>): Promise<void> {
    const before = this.groups()!;
    const { source, own } = { ...before, ...change };
    const mine = ++this.saves;
    this.groups.set({ ...before, source, own });
    this.error.set('');
    this.done.set('');
    try {
      await this.api.saveGroups({ source, own });
      if (mine === this.saves) this.done.set('Đã lưu nhóm máy.');
    } catch (error) {
      if (mine === this.saves) this.groups.set(before);
      this.error.set(`Chưa lưu được nhóm máy. ${errorText(error)}`);
    }
  }

  private own(): Group[] {
    return this.groups()?.own ?? [];
  }

  private free(name: string): boolean {
    const taken = this.own().some((g) => g.name === name);
    this.error.set(taken ? `Đã có nhóm tên ${name}.` : name ? '' : 'Tên nhóm không được để trống.');
    return !taken && !!name;
  }
}
