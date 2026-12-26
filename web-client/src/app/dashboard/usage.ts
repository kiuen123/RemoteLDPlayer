import { Component, computed, inject, signal } from '@angular/core';
import { Api, type Metrics } from '../core/api';
import { pollWhileVisible } from '../core/poll';

const number = new Intl.NumberFormat('vi-VN', { maximumFractionDigits: 1 });
const gb = (mb: number) => number.format(mb / 1024);

/** How loaded the host is. */
@Component({
  selector: 'app-usage',
  template: `
    @if (meters().length) {
      <dl class="usage" aria-label="Tài nguyên máy chủ">
        @for (m of meters(); track m.label) {
          <div>
            <dt>{{ m.label }}</dt>
            <dd>
              {{ m.value }}
              <span class="track" aria-hidden="true"
                ><span [style.width.%]="m.percent"></span
              ></span>
            </dd>
          </div>
        }
      </dl>
    }
  `,
})
export class Usage {
  private readonly api = inject(Api);
  private readonly metrics = signal<Metrics | null>(null);

  protected readonly meters = computed(() => {
    const m = this.metrics();
    if (!m) return [];
    const meter = (label: string, value: string, used: number, max: number) => ({
      label,
      value,
      percent: max > 0 ? Math.min(100, (used / max) * 100) : 0,
    });
    return [
      meter('CPU', `${Math.round(m.cpu_percent)}%`, m.cpu_percent, 100),
      meter('RAM', `${gb(m.ram_used_mb)}/${gb(m.ram_total_mb)} GB`, m.ram_used_mb, m.ram_total_mb),
      m.vram_used_mb === null || m.vram_total_mb === null
        ? meter('VRAM', 'Không đo được', 0, 0)
        : meter(
            'VRAM',
            `${gb(m.vram_used_mb)}/${gb(m.vram_total_mb)} GB`,
            m.vram_used_mb,
            m.vram_total_mb,
          ),
    ];
  });

  constructor() {
    pollWhileVisible(async () => {
      try {
        this.metrics.set(await this.api.metrics());
      } catch {
        this.metrics.set(null);
      }
    }, 3000);
  }
}
