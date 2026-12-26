import type { Page } from '@playwright/test';
import { Mock, expect, login, openViewer, test } from './support.ts';

const sizes = { desktop: { width: 1366, height: 768 }, phone: { width: 390, height: 844 } };

/** Saves a picture to test-results/screens for a person to look at, and checks nothing sticks out sideways. */
async function check(page: Page, name: string) {
  await page.screenshot({ path: `test-results/screens/${name}.png` });
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow, `${name} scrolls sideways`).toBe(0);
}

for (const [size, viewport] of Object.entries(sizes)) {
  test(`fits ${size}`, async ({ browser, baseURL }) => {
    // Opens its own context: touch can only be chosen when a context is made.
    const context = await browser.newContext({ baseURL, viewport, hasTouch: size === 'phone' });
    const page = await context.newPage();
    const mock = new Mock(page);
    await page.goto('/login');
    await expect(page.getByRole('heading', { name: 'MyLDRemote' })).toBeVisible();
    await check(page, `login-${size}`);

    await login(page, 'chu');
    await expect(page.locator('.card img').first()).toBeVisible();
    await page.waitForLoadState('networkidle').catch(() => {});
    await check(page, `dashboard-${size}`);
    await page.getByRole('button', { name: 'Tắt Thợ xây 1' }).click();
    await check(page, `confirm-${size}`);
    await page.keyboard.press('Escape');

    for (const [link, name] of [
      ['Người dùng', 'users'],
      ['Phiên', 'sessions'],
      ['Nhật ký', 'audit'],
    ]) {
      await page.getByRole('link', { name: link }).click();
      await expect(page.locator('tbody tr').first()).toBeVisible();
      await check(page, `${name}-${size}`);
    }

    await page.getByRole('link', { name: 'Cài đặt' }).click();
    await expect(page.getByLabel('CPU và RAM').first()).toBeChecked();
    await check(page, `settings-${size}`);
    await page.getByRole('link', { name: 'Máy ảo' }).click();
    await page.getByRole('link', { name: 'Chia nhóm máy' }).click();
    await page.getByLabel('Tự chia nhóm').check();
    await page.getByRole('button', { name: 'Chép nhóm từ LDMultiPlayer' }).click();
    await expect(page.getByLabel('Tên nhóm Boss')).toBeVisible();
    await check(page, `groups-${size}`);
    await page.getByRole('link', { name: 'Về danh sách máy' }).click();
    await page.getByRole('button', { name: 'Chọn mọi máy đang chạy' }).click();
    await expect(page.getByRole('combobox', { name: /^Macro/ })).toBeEnabled();
    await check(page, `chosen-${size}`);
    await page.getByRole('button', { name: 'Bỏ chọn tất cả' }).click();
    await openViewer(page, mock, 'chu');
    await expect(page.getByTestId('bitrate')).toContainText('kbps');
    await check(page, `viewer-${size}`);
    await page.getByRole('button', { name: 'Toàn màn hình' }).click();
    await expect(page.getByRole('button', { name: 'Thoát toàn màn hình' })).toBeVisible();
    await check(page, `fullscreen-${size}`);
    await context.close();
  });
}
