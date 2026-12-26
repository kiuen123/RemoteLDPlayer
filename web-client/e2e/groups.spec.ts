import { expect, login, test } from './support.ts';

test('shows the groups of LDMultiPlayer and chooses a whole group', async ({ page }) => {
  await login(page, 'chu');
  await expect(page.getByRole('heading', { level: 2 })).toHaveText([
    'Nông dân',
    'Boss',
    'Chưa có nhóm',
  ]);
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });
  await page.getByRole('button', { name: 'Chọn nhóm Nông dân', exact: true }).click();
  await expect(bar).toContainText('2 máy đã chọn'); // the third one is still starting
  await page.getByRole('button', { name: 'Chọn nhóm Boss', exact: true }).click();
  await expect(bar).toContainText('3 máy đã chọn');
  await page.getByRole('button', { name: 'Bỏ chọn nhóm Nông dân' }).click();
  await expect(bar).toContainText('1 máy đã chọn');
  await expect(page.getByLabel('Chọn Kho hàng 1', { exact: true })).toBeChecked();

  await page.getByLabel('Tìm theo tên').fill('kho hang');
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(['Boss']);
});

test('a user makes, renames, fills and deletes groups', async ({ page, mock }) => {
  await login(page);
  await page.getByRole('link', { name: 'Chia nhóm máy' }).click();
  await page.getByLabel('Tự chia nhóm').check();
  const own = async () => (await mock.log()).groups.own;
  const added = page.getByLabel('Tên nhóm mới');
  await added.fill('Chính');
  await page.keyboard.press('Enter');
  await added.fill('Phụ');
  await page.getByRole('button', { name: 'Thêm nhóm' }).click();
  await added.fill('Phụ');
  await page.getByRole('button', { name: 'Thêm nhóm' }).click();
  await expect(page.getByRole('alert').first()).toHaveText('Đã có nhóm tên Phụ.');

  await page.getByRole('combobox', { name: 'Thợ xây 1' }).selectOption('Chính');
  await page.getByRole('combobox', { name: 'Nông trại 1' }).selectOption('Chính');
  await page.getByRole('combobox', { name: 'Thợ xây 1' }).selectOption('Phụ');
  await page.getByLabel('Tên nhóm Chính').fill('Cày vàng');
  await page.keyboard.press('Enter');
  await expect.poll(own).toEqual([
    { name: 'Cày vàng', instances: ['ld9:1'] },
    { name: 'Phụ', instances: ['ld9:0'] },
  ]);
  await page.getByRole('button', { name: 'Xóa nhóm Phụ' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Xóa nhóm' }).click();
  await expect.poll(own).toEqual([{ name: 'Cày vàng', instances: ['ld9:1'] }]);

  await page.getByRole('link', { name: 'Về danh sách máy' }).click();
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(['Cày vàng', 'Chưa có nhóm']);
});

test('closes a group, keeps it closed after reload, and opens it again', async ({ page }) => {
  await login(page, 'chu');
  const closeBtn = page.getByRole('button', { name: 'Đóng nhóm Nông dân', exact: true });
  await expect(closeBtn).toHaveAttribute('aria-expanded', 'true');
  await closeBtn.click();

  const openBtn = page.getByRole('button', { name: 'Mở nhóm Nông dân', exact: true });
  await expect(openBtn).toHaveAttribute('aria-expanded', 'false');
  await expect(page.getByRole('heading', { level: 2, name: 'Nông dân' })).toBeVisible();
  await expect(page.locator('.card[data-id="ld9:0"]')).toHaveCount(0);

  await page.reload();
  await expect(page.getByRole('button', { name: 'Mở nhóm Nông dân', exact: true })).toHaveAttribute(
    'aria-expanded',
    'false',
  );
  await expect(page.locator('.card[data-id="ld9:0"]')).toHaveCount(0);

  await page.getByRole('button', { name: 'Mở nhóm Nông dân', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Đóng nhóm Nông dân', exact: true })).toBeVisible();
  await expect(page.locator('.card[data-id="ld9:0"]')).toHaveCount(1);
});

test('choosing all skips a closed group and shows chosen count on closed heading', async ({
  page,
}) => {
  await login(page, 'chu');
  const bar = page.getByRole('region', { name: 'Macro nhiều máy' });

  await page.getByRole('button', { name: 'Chọn nhóm Nông dân', exact: true }).click();
  await expect(bar).toContainText('2 máy đã chọn');
  await page.getByRole('button', { name: 'Đóng nhóm Nông dân', exact: true }).click();
  await expect(page.locator('.heading.group', { hasText: 'Nông dân' })).toContainText(
    'máy đang chạy, 2 thông báo, 2 đã chọn',
  );

  await page.getByRole('button', { name: 'Bỏ chọn tất cả', exact: true }).click();
  await expect(bar).toContainText('Chưa chọn máy');
  await page.getByRole('button', { name: 'Chọn mọi máy đang chạy', exact: true }).click();
  await expect(page.locator('.card[data-id="ld9:0"]')).toHaveCount(0);
  await expect(page.getByLabel('Chọn Kho hàng 1', { exact: true })).toBeChecked();
  await expect(page.locator('.heading.group', { hasText: 'Nông dân' })).not.toContainText(
    'đã chọn',
  );
});

test('the number of machines per row survives a reload and still fits a phone', async ({
  page,
}) => {
  const perRow = () =>
    page
      .locator('ul.grid')
      .first()
      .evaluate((ul) => getComputedStyle(ul).gridTemplateColumns.split(' ').length);
  await login(page, 'chu');
  const select = page.getByLabel('Số máy mỗi hàng');
  for (const n of [1, 10, 3]) {
    await select.selectOption(String(n));
    await expect.poll(perRow).toBe(n);
  }
  await page.reload();
  await expect(select).toHaveValue('3');
  await expect.poll(perRow).toBe(3);

  await page.setViewportSize({ width: 375, height: 812 });
  expect(await perRow()).toBe(3);
  await select.selectOption('10');
  await expect.poll(perRow).toBe(3); // no room for more
  const cut = await page
    .locator('.card')
    .evaluateAll((cards) => cards.filter((c) => c.scrollWidth > c.clientWidth).length);
  expect(cut).toBe(0);
  await select.selectOption('0');
  await expect.poll(perRow).toBe(1);
});
