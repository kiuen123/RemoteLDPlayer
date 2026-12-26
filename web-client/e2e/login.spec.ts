import { expect, login, test } from './support.ts';

test('asks for the TOTP code only when the server wants it', async ({ page }) => {
  await page.goto('/');
  await expect(page).toHaveURL(/\/login/);
  await page.getByLabel('Tên đăng nhập').fill('chu');
  await page.getByLabel('Mật khẩu').fill('sai');
  await page.getByRole('button', { name: 'Đăng nhập' }).click();
  await expect(page.getByRole('alert')).toHaveText('Tên đăng nhập hoặc mật khẩu chưa đúng.');
  await expect(page.getByLabel('Mã xác thực')).toHaveCount(0);

  await page.getByLabel('Mật khẩu').fill('mat-khau-test');
  await page.keyboard.press('Enter');
  const code = page.getByLabel('Mã xác thực');
  await expect(code).toBeFocused();
  await code.fill('000000');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toContainText('mã chưa đúng');
  await code.fill('123456');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Người dùng' })).toBeVisible();
});

test('returns to login when the session ends, then back to the same page', async ({
  page,
  mock,
}) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Phiên' }).click();
  await expect(page.getByRole('heading', { name: 'Phiên' })).toBeVisible();
  await mock.post('expire');
  await expect(page).toHaveURL(/\/login\?next=%2Fadmin%2Fsessions/);
  await page.getByLabel('Tên đăng nhập').fill('an');
  await page.getByLabel('Mật khẩu').fill('mat-khau-test');
  await page.keyboard.press('Enter');
  // "an" is not an admin, so the saved admin page falls back to the dashboard.
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
});

test('remembers the login for 30 days unless the user says no', async ({ page, context }) => {
  const days = async () =>
    ((await context.cookies()).find((c) => c.name === 'ldr_session')!.expires - Date.now() / 1000) /
    86400;
  await login(page, 'chu');
  expect(Math.round(await days())).toBe(30);
  // Still signed in, so the login page asks for nothing.
  await page.goto('/login?next=%2Fsettings');
  await expect(page).toHaveURL(/\/settings$/);

  await page.getByRole('button', { name: 'Đăng xuất' }).click();
  await page.getByLabel('Ghi nhớ đăng nhập').uncheck();
  await page.getByLabel('Tên đăng nhập').fill('an');
  await page.getByLabel('Mật khẩu').fill('mat-khau-test');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
  expect(await days()).toBeLessThan(1);
});

test('keeps the session on reload and ends it on logout', async ({ page }) => {
  await login(page);
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Máy ảo' })).toBeVisible();
  await page.getByRole('button', { name: 'Đăng xuất' }).click();
  await expect(page).toHaveURL(/\/login$/);
  await page.goto('/');
  await expect(page).toHaveURL(/\/login/);
});
