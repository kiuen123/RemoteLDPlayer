import { expect, login, test } from './support.ts';

test('creates a user, assigns instances and deletes the user', async ({ page, mock }) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Người dùng' }).click();
  await page.getByLabel('Tên đăng nhập').fill('binh');
  await page.getByLabel('Mật khẩu').fill('mat-khau-test');
  await page.getByLabel('Vai trò').selectOption('Chỉ xem');
  await page.getByLabel('Kho hàng 1').check();
  await page.getByRole('button', { name: 'Tạo người dùng' }).click();
  await expect(page.getByText('Đã tạo binh.')).toBeVisible();
  const row = page.getByRole('row', { name: /binh/ });
  await expect(row).toContainText('Kho hàng 1');

  await page.getByRole('button', { name: 'Gán máy cho binh' }).click();
  const form = page.locator('form', { hasText: 'Gán máy cho binh' });
  await expect(form.getByLabel('Kho hàng 1')).toBeChecked();
  await form.getByLabel('Đảo rồng 1').check();
  await form.getByRole('button', { name: 'Lưu danh sách máy' }).click();
  await expect(row).toContainText('Kho hàng 1, Đảo rồng 1');
  expect((await mock.log()).users.at(-1)).toMatchObject({
    username: 'binh',
    role: 'viewer',
    instances: ['ld9:2', 'ld9:3'],
  });

  await page.getByRole('button', { name: 'Xóa binh' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Xóa người dùng' }).click();
  await expect(row).toHaveCount(0);
});

test('resets unchecked boxes when switching user without saving', async ({ page }) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Người dùng' }).click();

  await page.getByRole('button', { name: 'Gán máy cho an' }).click();
  const formA = page.locator('form', { hasText: 'Gán máy cho an' });
  await formA.getByLabel('Kho hàng 1').check();
  await expect(formA.getByLabel('Kho hàng 1')).toBeChecked();

  await page.getByRole('button', { name: 'Gán máy cho khach' }).click();
  const formB = page.locator('form', { hasText: 'Gán máy cho khach' });
  await expect(formB).toBeVisible();
  await expect(formB.getByLabel('Kho hàng 1')).not.toBeChecked();
});

test('revokes a lease and lists the audit log', async ({ page, mock }) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Phiên' }).click();
  await page.getByRole('button', { name: 'Thu hồi quyền điều khiển Nông trại 1' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Thu hồi quyền' }).click();
  await expect
    .poll(async () => (await mock.log()).instances.find((i) => i.id === 'ld9:1')?.lease_user)
    .toBeNull();
  await expect(page.getByRole('row', { name: /Nông trại 1/ })).toContainText('Chưa có');

  await page.getByRole('link', { name: 'Nhật ký' }).click();
  await expect(page.getByRole('row', { name: /launch/ })).toContainText('Thành công');
  await expect(page.getByRole('row', { name: /login/ })).toContainText('Không rõ');
});
