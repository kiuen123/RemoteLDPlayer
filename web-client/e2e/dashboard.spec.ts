import { expect, login, test, uploadClip } from './support.ts';

test('shows every instance and host load, and filters them', async ({ page }) => {
  await login(page, 'chu');
  const cards = page.locator('.card');
  await expect(cards).toHaveCount(14);
  const usage = page.locator('.rail .usage');
  await expect(usage).toContainText('CPU');
  await expect(usage).toContainText('RAM');
  await expect(usage).toContainText('VRAM');
  await expect(usage).toContainText('23,8/64 GB');
  await expect(usage).not.toContainText('1/6');
  await expect(usage).not.toContainText('1/3');
  await expect(usage).not.toContainText('Đang xem');
  await expect(usage).not.toContainText('Đang điều khiển');
  await expect(page.locator('[data-id="ld9:1"]')).toContainText('an đang điều khiển');
  await expect(page.locator('[data-id="ld9:1"]')).toContainText('2 người xem');

  await page.getByLabel('Phiên bản').selectOption('LD14');
  await expect(cards).toHaveCount(5);
  await page.getByLabel('Phiên bản').selectOption('Tất cả');
  await page.getByRole('button', { name: 'Đang chạy 8' }).click();
  await expect(cards).toHaveCount(8);
  await page.getByRole('button', { name: 'Tất cả 14' }).click();
  await page.getByLabel('Tìm theo tên').fill('tho xay');
  await expect(cards).toHaveCount(2);
  await page.getByLabel('Tìm theo tên').fill('không có');
  await expect(page.getByText('Không có máy nào khớp.')).toBeVisible();
});

test('asks before quit and reboot, not before launch', async ({ page, mock }) => {
  await login(page, 'chu');
  await page.getByRole('button', { name: 'Tắt Thợ xây 1' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Tắt Thợ xây 1?');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  expect((await mock.log()).commands).toEqual([]);

  await page.getByRole('button', { name: 'Tắt Thợ xây 1' }).click();
  await dialog.getByRole('button', { name: 'Tắt máy' }).click();
  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Đã tắt');

  // After a "yes", Escape must still mean "no".
  await page.getByRole('button', { name: 'Khởi động lại Nông trại 1' }).click();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Khởi động lại Nông trại 1' }).click();
  await dialog.getByRole('button', { name: 'Khởi động lại' }).click();
  await page.getByRole('button', { name: 'Khởi động Thợ xây 1' }).click();
  await expect
    .poll(async () => (await mock.log()).commands)
    .toEqual(['quit ld9:0', 'reboot ld9:1', 'launch ld9:0']);
});

test('refreshes thumbnails only for cards on screen', async ({ page, mock }) => {
  await page.setViewportSize({ width: 1366, height: 420 });
  await login(page, 'chu');
  const hits = async (id: string) =>
    (await mock.log()).hits[`/api/v1/instances/${id}/thumbnail`] ?? 0;
  await expect.poll(() => hits('ld9:0')).toBe(1);
  expect(await hits('ld9:7')).toBe(0); // second row, below the fold
  await expect.poll(() => hits('ld9:0'), { timeout: 8000 }).toBe(2);

  await page.locator('[data-id="ld9:7"]').scrollIntoViewIfNeeded();
  await expect.poll(() => hits('ld9:7')).toBe(1);
  expect(await hits('ld14:4')).toBe(0); // not running, so it has no picture

  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { value: true });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await page.waitForTimeout(500); // requests already on their way
  const before = (await mock.log()).hits;
  await page.waitForTimeout(6000);
  expect((await mock.log()).hits).toEqual(before);
});

test('hides every command from a view-only account', async ({ page }) => {
  await login(page, 'khach');
  await expect(page.locator('.card')).toHaveCount(2);
  await expect(page.locator('.card').getByRole('button')).toHaveCount(0);
  await expect(page.getByRole('checkbox')).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'Macro nhiều máy' })).toHaveCount(0);
  await expect(page.getByRole('link', { name: 'Người dùng' })).toHaveCount(0);
  await page.getByRole('link', { name: 'Xem Thợ xây 1' }).click();
  await expect(page.getByText('Tài khoản của bạn chỉ xem được hình.')).toBeVisible();
});

test('runs one macro on several instances, reports failures and stops them', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await expect(bar.getByRole('button', { name: /^Chạy macro/ })).toBeDisabled();
  await page.getByLabel('Chọn Thợ xây 1').check();
  await page.getByLabel('Chọn Kho hàng 1').check();
  await page.getByLabel('Chọn Đảo rồng 1').check();
  await bar.getByRole('combobox', { name: /^Macro/ }).selectOption('Nhận quà hằng ngày');
  const run = bar.getByRole('button', { name: 'Chạy macro trên 3 máy' });
  await run.click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Chạy Nhận quà hằng ngày trên 3 máy?');
  await page.keyboard.press('Escape');
  expect((await mock.log()).commands).toEqual([]);

  await run.click();
  await dialog.getByRole('button', { name: 'Chạy macro' }).click();
  await expect(bar).toContainText('Đã chạy trên 2 máy. Đảo rồng 1: Máy này không hỗ trợ lệnh đó.');
  await expect(page.locator('[data-id="ld9:2"]')).toContainText('Macro: Nhận quà hằng ngày');
  await expect(bar).toContainText('2 máy đang chạy macro');

  // Without a choice, stop means every macro.
  await bar.getByRole('button', { name: 'Bỏ chọn tất cả' }).click();
  await bar.getByRole('button', { name: 'Dừng macro trên 2 máy' }).click();
  await expect(bar).toContainText('Không có macro nào đang chạy');
  expect((await mock.log()).commands.sort()).toEqual([
    'run ld9:0 Nhận quà hằng ngày',
    'run ld9:2 Nhận quà hằng ngày',
    'stop ld9:0',
    'stop ld9:2',
  ]);
});

test('chooses only running instances that the filter shows', async ({ page }) => {
  await login(page, 'chu');
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await page.getByLabel('Tìm theo tên').fill('tho xay');
  await bar.getByRole('button', { name: 'Chọn mọi máy đang chạy' }).click();
  await expect(bar).toContainText('2 máy đã chọn');
  await page.getByLabel('Tìm theo tên').fill('');
  await expect(bar).toContainText('2 máy đã chọn');
  await expect(page.getByRole('checkbox', { checked: true })).toHaveCount(2);
});

test('counts, filters and reads the notifications of apps', async ({ page }) => {
  await login(page, 'chu');
  const heading = page.locator('.heading.group', { hasText: 'Nông dân' });
  await expect(heading).toContainText('máy đang chạy, 2 thông báo');
  await page.getByRole('button', { name: 'Đóng nhóm Nông dân' }).click();
  await expect(heading).toContainText('2 thông báo');
  await page.getByRole('button', { name: 'Mở nhóm Nông dân' }).click();

  await page.getByRole('button', { name: 'Có thông báo 2' }).click();
  await expect(page.locator('.card')).toHaveCount(2);

  await page.getByRole('button', { name: '2 thông báo trên Thợ xây 1' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('heading', { level: 2 })).toHaveText('Thông báo của Thợ xây 1');
  // Whatever an app writes is shown as text.
  await expect(dialog.getByText('<b>Còn</b> 30 phút')).toBeVisible();
  await expect(dialog.getByRole('heading', { level: 3 })).toHaveText([
    'Khiên sắp hết',
    'com.example.game',
  ]);
  await dialog.getByRole('button', { name: 'Đóng' }).click();
  await expect(dialog).toBeHidden();
});

test('a view-only account sees the number of notifications but cannot read them', async ({
  page,
}) => {
  await login(page, 'khach');
  await expect(page.getByRole('img', { name: '2 thông báo' })).toBeVisible();
  await expect(page.getByRole('button', { name: /thông báo trên/ })).toHaveCount(0);
});

test('repeats from macro bar reach server and invalid count disables run', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await page.getByLabel('Chọn Thợ xây 1').check();
  await bar.getByRole('combobox', { name: /^Macro/ }).selectOption('Nhận quà hằng ngày');
  const times = bar.getByLabel('Số lần');
  const run = bar.getByRole('button', { name: 'Chạy macro trên 1 máy' });

  for (const bad of ['', '-1', '10000', '1.5']) {
    await times.fill(bad);
    await expect(run).toBeDisabled();
  }

  await times.fill('3');
  await expect(run).toBeEnabled();
  await run.click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Chạy 3 lần liên tiếp');
  await dialog.getByRole('button', { name: 'Chạy macro' }).click();

  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Macro 1/3: Nhận quà hằng ngày');
  expect((await mock.log()).commands).toEqual(['run ld9:0 Nhận quà hằng ngày x3']);
});

test('macro card opens one preview stream, keeps it over refreshes, and closes when group closes', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  await uploadClip(page, mock);

  // Without any macro running, no card opens a preview stream.
  await page.waitForTimeout(300);
  expect(await mock.sent('hello')).toEqual([]);

  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await page.getByLabel('Chọn Thợ xây 1').check();
  await bar.getByRole('combobox', { name: /^Macro/ }).selectOption('Nhận quà hằng ngày');
  await bar.getByRole('button', { name: 'Chạy macro trên 1 máy' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Chạy macro' }).click();

  const card = page.locator('[data-id="ld9:0"]');
  await expect(card.locator('app-live-picture canvas')).toBeVisible();
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(1);
  expect((await mock.sent('hello'))[0].mode).toBe(2);
  // Card without a macro still shows thumbnail only.
  await expect(page.locator('[data-id="ld9:1"] app-live-picture')).toHaveCount(0);

  // Two poll refreshes (3s each) keep the exact same single connection.
  await page.waitForTimeout(6500);
  expect((await mock.sent('hello')).length).toBe(1);

  // Closing the group destroys the live-picture component and closes its socket.
  await page.getByRole('button', { name: 'Đóng nhóm Nông dân', exact: true }).click();
  await expect(card).toHaveCount(0);
  await expect(page.locator('app-live-picture')).toHaveCount(0);
  // Opening the group again starts a fresh preview connection.
  await page.getByRole('button', { name: 'Mở nhóm Nông dân', exact: true }).click();
  await expect.poll(async () => (await mock.sent('hello')).length).toBe(2);
  expect((await mock.sent('hello'))[1].mode).toBe(2);
});

test('runs endless macro with 0, shows ∞, cancels only that card, and hides cancel from viewer', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await page.getByLabel('Chọn Thợ xây 1').check();
  await page.getByLabel('Chọn Kho hàng 1').check();
  await bar.getByRole('combobox', { name: /^Macro/ }).selectOption('Nhận quà hằng ngày');
  await bar.getByLabel('Số lần (0 là vô hạn)').fill('0');
  await bar.getByRole('button', { name: 'Chạy macro trên 2 máy' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Lặp vô hạn cho tới khi bạn hủy');
  await dialog.getByRole('button', { name: 'Chạy macro' }).click();

  const first = page.locator('[data-id="ld9:0"]');
  const other = page.locator('[data-id="ld9:2"]');
  await expect(first).toContainText('Macro 1/∞: Nhận quà hằng ngày');
  await expect(other).toContainText('Macro 1/∞: Nhận quà hằng ngày');

  // Check viewer account first: sees the endless macro text on ld9:0, no cancel button.
  await page.getByRole('button', { name: 'Đăng xuất' }).click();
  await login(page, 'khach');
  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Macro 1/∞: Nhận quà hằng ngày');
  await expect(page.getByRole('button', { name: /Hủy macro/ })).toHaveCount(0);

  // Back as admin: cancel only ld9:0, ld9:2 keeps running.
  await page.getByRole('button', { name: 'Đăng xuất' }).click();
  await login(page, 'chu');
  await first.getByRole('button', { name: 'Hủy macro trên Thợ xây 1' }).click();
  await expect(first.getByRole('button', { name: 'Hủy macro trên Thợ xây 1' })).toHaveCount(0);
  await expect(other.getByRole('button', { name: 'Hủy macro trên Kho hàng 1' })).toBeVisible();
  expect((await mock.log()).commands.sort()).toEqual([
    'run ld9:0 Nhận quà hằng ngày x0',
    'run ld9:2 Nhận quà hằng ngày x0',
    'stop ld9:0',
  ]);
});

test('shows host off on every card, stops thumbnail requests, and recovers when host returns', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  await expect(page.locator('.card img').first()).toBeVisible();

  await mock.post('host-off', { off: true });
  await expect(
    page.getByText('Host đang tắt. Danh sách tự cập nhật khi host bật lại.'),
  ).toBeVisible({ timeout: 8000 });
  await expect(page.locator('.card img')).toHaveCount(0);
  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Host đang tắt');
  await expect(page.locator('[data-id="ld9:0"] a')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Tắt Thợ xây 1' })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Chọn mọi máy đang chạy' })).toBeDisabled();

  const before = (await mock.log()).hits['/api/v1/instances/ld9:0/thumbnail'] ?? 0;
  await page.waitForTimeout(6000);
  expect((await mock.log()).hits['/api/v1/instances/ld9:0/thumbnail'] ?? 0).toBe(before);

  await mock.post('host-off', { off: false });
  await expect(page.locator('.card img').first()).toBeVisible({ timeout: 8000 });
  await expect(page.getByRole('button', { name: 'Tắt Thợ xây 1' })).toBeEnabled();
});

test('a card starts with looking only, and its button switches to touching right there', async ({
  page,
  mock,
}) => {
  await login(page, 'an');
  await uploadClip(page, mock);
  const card = page.locator('[data-id="ld9:0"]');
  const toControl = card.getByRole('button', { name: 'Đang chỉ xem Thợ xây 1, bấm để điều khiển' });
  const toView = card.getByRole('button', { name: 'Đang điều khiển Thợ xây 1, bấm để chỉ xem' });
  await expect(toControl).toBeVisible();
  expect(await mock.sent('hello')).toEqual([]);

  await toControl.click();
  const pad = card.getByRole('application', { name: /^Điều khiển Thợ xây 1/ });
  await expect(pad.locator('canvas')).toBeVisible();
  expect(await mock.sent('hello')).toMatchObject([{ mode: 1, preset: 1 }]);
  // Nothing lies over the picture, and a tap does not open the viewer page.
  await expect(card.getByRole('checkbox')).toHaveCount(0);
  await expect(card.getByRole('link')).toHaveCount(0);
  const box = (await pad.boundingBox())!;
  await page.mouse.click(box.x + box.width / 4, box.y + box.height / 2);
  await expect.poll(async () => (await mock.sent('touch')).length).toBeGreaterThanOrEqual(2);
  const [down] = await mock.sent('touch');
  expect(down.act).toBe(0);
  await expect(page).toHaveURL('/');

  await page.keyboard.press('a');
  await expect.poll(async () => (await mock.sent('key')).length).toBe(2);
  await page.keyboard.press('Control+Alt+q');
  await expect(toView).toBeFocused();

  await toView.click();
  await expect(card.getByRole('link', { name: 'Xem Thợ xây 1' })).toBeVisible();
  await expect(card.locator('app-live-picture')).toHaveCount(0);
  await expect(toControl).toBeVisible();

  // Not remembered: a new visit looks only.
  await toControl.click();
  await expect(toView).toBeVisible();
  await page.reload();
  await expect(toControl).toBeVisible();
});

test('a card says so when somebody else has the control', async ({ page, mock }) => {
  await login(page, 'chu');
  await uploadClip(page, mock);
  const card = page.locator('[data-id]').filter({ hasText: 'đang điều khiển' }).first();
  await card.getByRole('button', { name: /bấm để điều khiển$/ }).click();
  await expect(card.locator('.shot').getByRole('status')).not.toBeEmpty();
});

test('a user who may only view gets no switch', async ({ page }) => {
  await login(page, 'khach');
  await expect(page.getByRole('link', { name: 'Xem Thợ xây 1' })).toBeVisible();
  await expect(page.getByRole('button', { name: /bấm để điều khiển$/ })).toHaveCount(0);
});

test('forgets a chosen instance when it stops and starts again', async ({ page }) => {
  await login(page, 'chu');
  let overrideState: string | null = null;
  await page.route('**/api/v1/instances', async (route) => {
    const response = await route.fetch();
    if (!overrideState) {
      await route.fulfill({ response });
      return;
    }
    const list = (await response.json()) as { id: string; state: string }[];
    const updated = list.map((i) => (i.id === 'ld9:0' ? { ...i, state: overrideState! } : i));
    await route.fulfill({ response, json: updated });
  });

  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  const box = page.getByLabel('Chọn Thợ xây 1');
  await box.check();
  await expect(bar).toContainText('1 máy đã chọn');

  overrideState = 'stopped';
  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Đã tắt', { timeout: 8000 });
  await expect(box).toHaveCount(0);

  overrideState = 'running';
  await expect(page.locator('[data-id="ld9:0"]')).toContainText('Đang chạy', { timeout: 8000 });
  await expect(box).not.toBeChecked();
});
