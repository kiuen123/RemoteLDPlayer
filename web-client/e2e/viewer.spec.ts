import type { Page } from '@playwright/test';
import {
  HEIGHT,
  WIDTH,
  expect,
  login,
  openViewer,
  picturePoint,
  test,
  uploadClip,
} from './support.ts';

/** Reads the shown picture back at points given as 0..1. */
const pixels = (page: Page, points: [number, number][]) =>
  page.evaluate((points) => {
    const source = document.querySelector('canvas')!;
    const copy = new OffscreenCanvas(source.width, source.height).getContext('2d')!;
    copy.drawImage(source, 0, 0);
    return points.map(([x, y]) => [
      ...copy.getImageData(x * source.width, y * source.height, 1, 1).data.slice(0, 3),
    ]);
  }, points);

const near = (actual: number[], wanted: number[]) =>
  actual.every((v, i) => Math.abs(v - wanted[i]) < 40);

test('decodes real H.264 and shows live numbers', async ({ page, mock }) => {
  await openViewer(page, mock);
  const [left, right] = await pixels(page, [
    [0.25, 0.3],
    [0.75, 0.3],
  ]);
  expect(near(left, [255, 0, 0]), `left is ${left}`).toBe(true);
  expect(near(right, [0, 0, 255]), `right is ${right}`).toBe(true);

  // The white bar moves, so the bottom strip must differ between two moments.
  const strip = () =>
    pixels(
      page,
      Array.from({ length: 32 }, (_, i): [number, number] => [(i + 0.5) / 32, 0.95]),
    );
  const first = JSON.stringify(await strip());
  await expect.poll(async () => JSON.stringify(await strip())).not.toBe(first);

  await expect
    .poll(async () => Number(await page.getByTestId('fps').textContent()))
    .toBeGreaterThan(5);
  await expect(page.getByTestId('rtt')).toHaveText(/^\s*\d+ ms\s*$/);
  await expect(page.getByTestId('bitrate')).toHaveText('1.850 kbps');
  expect((await mock.sent('hello'))[0]).toMatchObject({ proto: 1, mode: 1, preset: 1, encoder: 0 });
});

test('a view-only account sends nothing to the instance', async ({ page, mock }) => {
  await openViewer(page, mock, 'khach');
  const p = await picturePoint(page, 0.5, 0.5);
  await page.mouse.click(p.x, p.y);
  await page.keyboard.press('KeyW');
  await expect(page.getByText('Tài khoản của bạn chỉ xem được hình.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Quay lại' })).toHaveCount(0);
  await expect(page.getByLabel('Độ nét')).toBeDisabled();
  await page.waitForTimeout(200);
  expect(await mock.sent('touch')).toEqual([]);
  expect(await mock.sent('key')).toEqual([]);
  expect((await mock.sent('hello'))[0].mode).toBe(0);
});

test('controls at once: sends touches, wheel, keys and text', async ({ page, mock }) => {
  await openViewer(page, mock);

  const from = await picturePoint(page, 0.25, 0.5);
  const to = await picturePoint(page, 0.75, 0.25);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 20 });
  await page.mouse.up();
  const touches = await mock.sent('touch');
  expect(touches[0].act).toBe(0);
  expect(touches[0].x).toBeCloseTo(0.25, 2);
  expect(touches[0].y).toBeCloseTo(0.5, 2);
  expect(touches.at(-1)!.act).toBe(2);
  expect(touches.at(-1)!.x).toBeCloseTo(0.75, 2);
  expect(touches.at(-1)!.y).toBeCloseTo(0.25, 2);
  expect(touches.slice(1, -1).every((t) => t.act === 1)).toBe(true);

  // A press on the black bar beside the picture is not a touch.
  const box = (await page.locator('.stage').boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + 4);
  expect(await mock.sent('touch')).toHaveLength(touches.length);

  await page.mouse.move(to.x, to.y);
  await page.mouse.wheel(0, -100);
  // One finger more that goes down the picture, which shows what is above.
  const finger = async (act: number) =>
    (await mock.sent('touch')).slice(touches.length).filter((t) => t.act === act);
  await expect.poll(async () => (await finger(2)).length).toBe(1);
  expect((await finger(2))[0].y - (await finger(0))[0].y).toBeCloseTo(0.12, 2);
  expect(await mock.sent('scroll')).toEqual([]);

  await page.keyboard.press('KeyW');
  await page.keyboard.press('ArrowRight');
  await expect
    .poll(async () => (await mock.sent('key')).map((k) => [k.act, k.scancode]))
    .toEqual([
      [0, 0x11],
      [1, 0x11],
      [0, 0xe04d],
      [1, 0xe04d],
    ]);

  await page.getByLabel('Gõ chữ gửi vào máy ảo').fill('Xin chào');
  await page.keyboard.press('Enter');
  await expect.poll(async () => (await mock.sent('text'))[0]?.text).toBe('Xin chào');
});

test('pastes the clipboard as text without leaving Ctrl down', async ({ page, mock, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await openViewer(page, mock);
  await page.evaluate(() => navigator.clipboard.writeText('Dán chữ'));
  await page.locator('.stage').focus();
  await page.keyboard.press('Control+KeyV');
  await expect.poll(async () => (await mock.sent('text'))[0]?.text).toBe('Dán chữ');
  const { uplink } = await mock.log();
  const order = uplink.flatMap((m) =>
    m.type === 'key' ? [`${m.act}:${m.scancode}`] : m.type === 'text' ? ['text'] : [],
  );
  expect(order).toEqual(['0:29', '1:29', 'text']);
});

test('several fingers get their own pointer ids', async ({ page, mock }) => {
  await openViewer(page, mock);
  const a = await picturePoint(page, 0.25, 0.5);
  const b = await picturePoint(page, 0.75, 0.5);
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', touchPoints: object[]) =>
    cdp.send('Input.dispatchTouchEvent', { type, touchPoints } as never);
  await touch('touchStart', [{ ...a, id: 1 }]);
  await touch('touchStart', [
    { ...a, id: 1 },
    { ...b, id: 2 },
  ]);
  await touch('touchMove', [
    { ...b, id: 1 },
    { ...a, id: 2 },
  ]);
  await touch('touchEnd', []);
  await expect
    .poll(async () => (await mock.sent('touch')).filter((t) => t.act === 2).length)
    .toBe(2);
  const touches = await mock.sent('touch');
  expect(touches.filter((t) => t.act === 0).map((t) => t.pointer_id)).toEqual([0, 1]);
  expect(touches.filter((t) => t.act === 1).length).toBeGreaterThanOrEqual(2);
});

test('releases held input on blur, and Ctrl+Alt+Q leaves the picture', async ({ page, mock }) => {
  await openViewer(page, mock);
  const p = await picturePoint(page, 0.5, 0.5);
  await page.mouse.move(p.x, p.y);
  await page.mouse.down();
  await page.keyboard.down('KeyW');
  await page.evaluate(() => window.dispatchEvent(new Event('blur')));
  await expect
    .poll(async () => (await mock.log()).uplink.slice(-2))
    .toMatchObject([
      { type: 'touch', act: 3 },
      { type: 'key', act: 1, scancode: 0x11 },
    ]);
  await page.keyboard.up('KeyW');
  await page.mouse.up();

  await page.locator('.stage').focus();
  await page.keyboard.press('Control+Alt+KeyQ');
  await expect(page.getByRole('button', { name: 'Toàn màn hình' })).toBeFocused();
  const keys = await mock.sent('key');
  const down = keys.filter((k) => k.act === 0).length;
  expect(keys.length - down).toBe(down);
});

test('runs actions and macros and changes quality', async ({ page, mock }) => {
  await openViewer(page, mock);
  await page.getByRole('button', { name: 'Quay lại' }).click();
  await page.getByRole('button', { name: 'Chạy Thợ xây speed run' }).click();
  await expect(page.getByText('Đang chạy macro.')).toBeVisible();
  await page.getByRole('button', { name: 'Dừng macro' }).click();
  await expect(page.getByText('Đã dừng macro.')).toBeVisible();
  expect((await mock.sent('action')).map((a) => a.action)).toEqual([1]);
  expect((await mock.log()).commands).toEqual(['run ld9:0 Thợ xây speed run']);
  expect((await mock.sent('macro')).map((m) => [m.act, m.name])).toEqual([[0, '']]);

  await page.getByLabel('Độ nét').selectOption('HD mượt (720p, 60 FPS)');
  await expect
    .poll(async () => (await mock.sent('quality')).at(-1))
    .toMatchObject({ preset: 2, encoder: 0 });
});

test('takes control back by acting, and waits while somebody else has it', async ({
  page,
  mock,
}) => {
  await openViewer(page, mock);
  const held = async () =>
    (await mock.log()).instances.find((i) => i.id === 'ld9:0')?.lease_user ?? null;
  await expect.poll(held).toBe('an');
  await mock.post('free', { id: 'ld9:0' }); // as after a minute without input
  expect(await held()).toBeNull();
  const p = await picturePoint(page, 0.5, 0.5);
  await page.mouse.click(p.x, p.y);
  await expect.poll(held).toBe('an');

  await page.getByRole('link', { name: 'Về danh sách máy' }).click();
  await page.getByRole('button', { name: 'Đăng xuất' }).click();
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Xem Nông trại 1' }).click();
  await expect(page.getByText('Người khác đang dùng máy này.')).toBeVisible();
  await mock.post('free', { id: 'ld9:1' });
  await page.getByRole('button', { name: 'Màn hình chính' }).click();
  await expect(page.getByText('Người khác đang dùng máy này.')).toHaveCount(0);
});

test('reconnects with a new ticket and has control again', async ({ page, mock }) => {
  await openViewer(page, mock);
  await mock.post('drop');
  await expect(page.getByText('Mất kết nối. Đang thử kết nối lại.')).toBeVisible();
  await expect(page.locator('.overlay')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Quay lại' })).toBeEnabled();
  expect((await mock.log()).hits['/api/v1/ws-ticket']).toBe(2);
});

test('recovers from a broken picture by asking for a keyframe', async ({ page, mock }) => {
  await openViewer(page, mock);
  // An IDR with a broken SPS and PPS makes the decoder fail.
  const broken = '0000000167ffffffff' + '0000000168ffff' + '00000001658884' + '0001';
  const length = (broken.length / 2).toString(16).padStart(8, '0');
  await mock.post('raw', { hex: '02' + '0'.repeat(16) + length + broken });
  await expect.poll(async () => (await mock.sent('keyframe_request')).length).toBeGreaterThan(0);
  await expect
    .poll(async () => Number(await page.getByTestId('fps').textContent()))
    .toBeGreaterThan(5);
  await expect(page.locator('.overlay')).toHaveCount(0);
});

test('stops and explains when the instance is not running', async ({ page, mock }) => {
  await mock.post('hello-result', { name: 'INSTANCE_NOT_RUNNING' });
  await login(page);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.getByText('Máy này chưa chạy.')).toBeVisible();
  await mock.post('hello-result', { name: 'OK' });
  await page.getByRole('button', { name: 'Kết nối lại' }).click();
  await expect(page.getByText('Đã kết nối. Đang đợi hình.')).toBeVisible();
});

test('retries NOT_FOUND after being live, and stops immediately when never live', async ({
  page,
  mock,
}) => {
  await mock.post('hello-result', { name: 'NOT_FOUND' });
  await login(page);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.getByText('Không tìm thấy mục này.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Kết nối lại' })).toBeVisible();

  await mock.post('hello-result', { name: 'OK' });
  await page.getByRole('button', { name: 'Kết nối lại' }).click();
  await expect(page.getByText('Đã kết nối. Đang đợi hình.')).toBeVisible();

  await mock.post('hello-result', { name: 'NOT_FOUND' });
  await mock.post('drop');
  await expect(page.getByText('Mất kết nối. Đang thử kết nối lại.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Kết nối lại' })).toHaveCount(0);
  await expect(page.getByText('Không tìm thấy mục này.')).toBeVisible();

  await mock.post('hello-result', { name: 'OK' });
  await expect(page.getByText('Đã kết nối. Đang đợi hình.')).toBeVisible({ timeout: 15_000 });
});

test('says that ADB is off, and shows the picture once it is on', async ({ page, mock }) => {
  await mock.post('hello-result', { name: 'ACTION_UNSUPPORTED' });
  await login(page);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.getByText(/hãy bật ADB trong cài đặt LDPlayer/)).toBeVisible();
  await mock.post('hello-result', { name: 'OK' });
  await expect(page.getByText('Đã kết nối. Đang đợi hình.')).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/hãy bật ADB/)).toHaveCount(0);
});

test('says so when the browser cannot decode the picture at all', async ({ page }) => {
  await page.addInitScript(() => {
    Reflect.deleteProperty(window, 'VideoDecoder');
    Reflect.deleteProperty(window, 'MediaSource');
  });
  await login(page);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.getByText('Trình duyệt này không giải mã được hình H.264')).toBeVisible();
});

test('without WebCodecs, as on plain http, a video element shows the picture', async ({
  page,
  mock,
}) => {
  await login(page);
  await uploadClip(page, mock); // needs WebCodecs itself
  await page.addInitScript(() => Reflect.deleteProperty(window, 'VideoDecoder'));
  await page.goto('/view/ld9:0');
  await expect(page.locator('.overlay')).toHaveCount(0);
  await expect
    .poll(async () => Number(await page.getByTestId('fps').innerText()), { timeout: 10_000 })
    .toBeGreaterThan(20);

  const look = () =>
    page.evaluate(() => {
      const video = document.querySelector('video')!;
      const canvas = new OffscreenCanvas(video.videoWidth, video.videoHeight);
      const g = canvas.getContext('2d')!;
      g.drawImage(video, 0, 0);
      const at = (x: number) => [...g.getImageData(x * canvas.width, 20, 1, 1).data];
      return {
        size: [canvas.width, canvas.height],
        left: at(0.25),
        right: at(0.75),
        behind: video.buffered.end(video.buffered.length - 1) - 1 - video.currentTime,
      };
    });
  const seen = await look();
  expect(seen.size).toEqual([WIDTH, HEIGHT]);
  expect(seen.left[0]).toBeGreaterThan(200);
  expect(seen.left[2]).toBeLessThan(60);
  expect(seen.right[2]).toBeGreaterThan(200);
  expect(seen.right[0]).toBeLessThan(60);
  expect(seen.behind).toBeLessThan(0.4);

  const point = await picturePoint(page, 0.25, 0.5);
  await page.mouse.click(point.x, point.y);
  await expect.poll(async () => (await mock.sent('touch')).length).toBeGreaterThanOrEqual(2);

  // The same page shows the next machine, and a card in the list works the same way.
  const tabs = page.getByRole('navigation', { name: 'Máy đang chạy' });
  await tabs.getByRole('link', { name: 'Nông trại 1' }).click();
  await expect(page.locator('.overlay')).toHaveCount(0);
  await expect.poll(async () => (await look()).left[0]).toBeGreaterThan(200);
  await page.getByRole('link', { name: 'Về danh sách máy' }).click();
  await page.getByRole('button', { name: 'Đang chỉ xem Thợ xây 1, bấm để điều khiển' }).click();
  await expect(page.locator('[data-id="ld9:0"] video')).toBeVisible();
});

test('switches by tab, keeps a picture, and Back goes to the list', async ({ page, mock }) => {
  await openViewer(page, mock);
  const tabs = page.getByRole('navigation', { name: 'Máy đang chạy' });
  await expect(tabs.getByRole('link', { name: 'Thợ xây 1' })).toHaveAttribute(
    'aria-current',
    'page',
  );
  await tabs.getByRole('link', { name: 'Nông trại 1' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Nông trại 1');
  await expect(tabs.getByRole('link', { name: 'Nông trại 1' })).toHaveAttribute(
    'aria-current',
    'page',
  );
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(2);
  await expect(page.locator('.overlay')).toHaveCount(0);
  await expect(page.locator('.stage')).toBeFocused();

  await page.goBack();
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
});

test('switches by Ctrl+Alt+PageDown and Ctrl+Alt+2 and releases held keys', async ({
  page,
  mock,
}) => {
  await openViewer(page, mock);
  await page.locator('.stage').focus();
  await page.keyboard.down('KeyW');
  await expect.poll(async () => (await mock.sent('key')).length).toBe(1);

  await page.keyboard.press('Control+Alt+PageDown');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Nông trại 1');
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(2);
  await expect
    .poll(async () => (await mock.sent('key')).map((k) => [k.act, k.scancode]))
    .toEqual([
      [0, 0x11], // KeyW down
      [0, 0x1d], // ControlLeft down (modifier of Ctrl+Alt+PageDown)
      [0, 0x38], // AltLeft down (modifier of Ctrl+Alt+PageDown)
      [1, 0x11], // KeyW released
      [1, 0x1d], // ControlLeft released
      [1, 0x38], // AltLeft released
    ]);
  await page.keyboard.up('KeyW');

  await page.keyboard.press('Control+Alt+Digit2');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Nông trại 1');
  await page.keyboard.press('Control+Alt+Digit1');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Thợ xây 1');
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(3);

  const sentCodes = (await mock.sent('key')).map((k) => k.scancode);
  expect(sentCodes).not.toContain(0xe051); // PageDown
  expect(sentCodes).not.toContain(0x03); // Digit2
  expect(sentCodes).not.toContain(0x02); // Digit1
});

test('next button works in fullscreen and stays fullscreen', async ({ page, mock }) => {
  await openViewer(page, mock);
  await page.getByRole('button', { name: 'Toàn màn hình' }).click();
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true);
  await expect(page.getByRole('navigation', { name: 'Máy đang chạy' })).toBeHidden();

  await page.getByRole('button', { name: 'Máy sau' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Nông trại 1');
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true);
  await expect(page.locator('.overlay')).toHaveCount(0);
});

test('a view-only account can switch instances', async ({ page, mock }) => {
  await openViewer(page, mock, 'khach');
  await page
    .getByRole('navigation', { name: 'Máy đang chạy' })
    .getByRole('link', { name: 'Nông trại 1' })
    .click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Nông trại 1');
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(2);
  await expect(page.locator('.overlay')).toHaveCount(0);
  await expect(page.getByText('Ctrl+Alt+PageUp/PageDown')).toBeVisible();
});

test('choosing Full HD sends quality preset 3 and shows the upscale note', async ({
  page,
  mock,
}) => {
  await openViewer(page, mock);
  await page.getByLabel('Độ nét').selectOption('Full HD (1080p, 30 FPS)');
  await expect.poll(async () => (await mock.sent('quality')).at(-1)).toMatchObject({ preset: 3 });
  await expect(
    page.getByText(/Android trong máy này chạy \d+x\d+, nên Full HD chỉ phóng to hình/),
  ).toBeVisible();
});

test('viewer starts a macro 3 times, shows progress, and still sends touches', async ({
  page,
  mock,
}) => {
  await openViewer(page, mock);
  await page.getByLabel('Số lần').fill('3');
  await page.getByRole('button', { name: 'Chạy Thợ xây speed run' }).click();
  expect((await mock.log()).commands).toEqual(['run ld9:0 Thợ xây speed run x3']);
  await expect(
    page.getByText(
      'Đang chạy macro, lần 1/3. Bạn vẫn chạm và gõ được, nhưng chạm cùng lúc với macro thì game có thể hiểu là hai ngón.',
    ),
  ).toBeVisible({ timeout: 8000 });

  const p = await picturePoint(page, 0.5, 0.5);
  await page.mouse.click(p.x, p.y);
  await expect.poll(async () => (await mock.sent('touch')).length).toBeGreaterThanOrEqual(2);
});

test('on a phone the tabs neither move the page nor push keys off the screen', async ({
  page,
  mock,
}) => {
  await page.setViewportSize({ width: 375, height: 640 });
  await openViewer(page, mock, 'chu');
  const tabs = page.getByRole('navigation', { name: 'Máy đang chạy' });
  await tabs.getByRole('link', { name: 'Thợ xây 2' }).click();
  await expect(tabs.getByRole('link', { name: 'Thợ xây 2' })).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole('button', { name: 'Toàn màn hình' })).toBeInViewport({ ratio: 1 });

  await page.evaluate(() => scrollTo(0, 400));
  const at = await page.evaluate(() => scrollY);
  expect(at).toBeGreaterThan(100);
  await page.waitForTimeout(5500); // one refresh of the list
  expect(await page.evaluate(() => scrollY)).toBe(at);
});
