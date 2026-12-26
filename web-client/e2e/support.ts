import { type Page, test as base, expect } from '@playwright/test';
import type { Uplink } from '../src/app/core/protocol/codec.ts';

export { expect };

export const WIDTH = 640;
export const HEIGHT = 360;

export interface Log {
  commands: string[];
  uplink: Uplink[];
  hits: Record<string, number>;
  users: { username: string; role: string; instances: string[] }[];
  instances: { id: string; lease_user: string | null }[];
  settings: { encoder: string; android: string[] };
  groups: { source: string; own: { name: string; instances: string[] }[] };
}

export class Mock {
  constructor(private readonly page: Page) {}
  async post(path: string, data: object = {}): Promise<void> {
    expect((await this.page.request.post(`/test/${path}`, { data })).ok()).toBe(true);
  }
  async log(): Promise<Log> {
    return (await this.page.request.get('/test/log')).json();
  }
  /** Uplink messages of one type, oldest first. */
  async sent<T extends Uplink['type']>(type: T): Promise<Extract<Uplink, { type: T }>[]> {
    const { uplink } = await this.log();
    return uplink.filter((m): m is Extract<Uplink, { type: T }> => m.type === type);
  }
}

export const test = base.extend<{ mock: Mock; expectedError: RegExp | null }>({
  /** Console errors that a test causes on purpose. */
  expectedError: [null, { option: true }],
  mock: [
    async ({ page, expectedError }, use) => {
      const mock = new Mock(page);
      await mock.post('reset');
      const problems: string[] = [];
      page.on('pageerror', (e) => problems.push(String(e)));
      page.on('console', (m) => {
        // Failed requests are logged by the browser itself and are part of several tests.
        if (m.type() !== 'error' || /Failed to load resource|WebSocket/.test(m.text())) return;
        if (!expectedError?.test(m.text())) problems.push(m.text());
      });
      await use(mock);
      expect(problems, 'page errors, including CSP violations').toEqual([]);
    },
    { auto: true },
  ],
});

export async function login(page: Page, username = 'an'): Promise<void> {
  await page.context().clearCookies(); // the login page is skipped while signed in
  await page.goto('/login');
  await page.getByLabel('Tên đăng nhập').fill(username);
  await page.getByLabel('Mật khẩu').fill('mat-khau-test');
  await page.getByRole('button', { name: 'Đăng nhập' }).click();
  if (username === 'chu') {
    await page.getByLabel('Mã xác thực').fill('123456');
    await page.getByRole('button', { name: 'Đăng nhập' }).click();
  }
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
}

/** Encodes one second of real H.264 in the browser: red left, blue right, a white bar that moves. */
export async function uploadClip(page: Page, mock: Mock): Promise<void> {
  const clip = await page.evaluate(
    async ([width, height]) => {
      const frames: { key: boolean; data: string }[] = [];
      let failure: unknown = null;
      const encoder = new VideoEncoder({
        output: (chunk) => {
          const bytes = new Uint8Array(chunk.byteLength);
          chunk.copyTo(bytes);
          frames.push({
            key: chunk.type === 'key',
            data: btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join('')),
          });
        },
        error: (e) => (failure = e),
      });
      const codec = 'avc1.42E01F';
      encoder.configure({
        codec,
        width,
        height,
        bitrate: 1_000_000,
        framerate: 30,
        latencyMode: 'realtime',
        avc: { format: 'annexb' },
      });
      const canvas = new OffscreenCanvas(width, height);
      const g = canvas.getContext('2d')!;
      for (let i = 0; i < 30; i++) {
        g.fillStyle = '#ff0000';
        g.fillRect(0, 0, width / 2, height);
        g.fillStyle = '#0000ff';
        g.fillRect(width / 2, 0, width / 2, height);
        g.fillStyle = '#ffffff';
        g.fillRect((i * width) / 30, height - 40, 20, 40);
        const frame = new VideoFrame(canvas, { timestamp: (i * 1e6) / 30 });
        encoder.encode(frame, { keyFrame: i === 0 });
        frame.close();
      }
      await encoder.flush();
      if (failure) throw failure;
      return { codec, width, height, frames };
    },
    [WIDTH, HEIGHT],
  );
  expect(clip.frames).toHaveLength(30);
  await mock.post('clip', clip);
}

export async function openViewer(page: Page, mock: Mock, user = 'an'): Promise<void> {
  await login(page, user);
  await uploadClip(page, mock);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.locator('.stage')).toBeVisible(); // the page itself loads later
  await expect(page.locator('.overlay')).toHaveCount(0);
}

/** Screen position of a point given as 0..1 of the picture. */
export async function picturePoint(page: Page, x: number, y: number) {
  const box = (await page.locator('.stage').boundingBox())!;
  const scale = Math.min(box.width / WIDTH, box.height / HEIGHT);
  return {
    x: box.x + box.width / 2 + (x - 0.5) * WIDTH * scale,
    y: box.y + box.height / 2 + (y - 0.5) * HEIGHT * scale,
  };
}
