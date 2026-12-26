import { Component, input } from '@angular/core';
import type { Instance } from '../core/api';

/** Checkboxes named "instances"; read them with FormData. */
@Component({
  selector: 'app-instance-picker',
  template: `
    <fieldset>
      <legend>Máy được phép dùng</legend>
      <div class="checks">
        @for (i of instances(); track i.id) {
          <label class="check">
            <input
              type="checkbox"
              name="instances"
              [value]="i.id"
              [checked]="chosen().includes(i.id)"
            />
            {{ i.name }}
          </label>
        } @empty {
          <p class="micro">Chưa có máy nào.</p>
        }
      </div>
    </fieldset>
  `,
})
export class InstancePicker {
  readonly instances = input.required<Instance[]>();
  readonly chosen = input<string[]>([]);
}
