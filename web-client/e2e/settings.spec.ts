import { expect, login, openViewer, test } from './support.ts';

test('there is no choice of encoder, since Android encodes by itself', async ({ page, mock }) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  await expect(page.getByRole('heading', { name: 'Trình duyệt này' })).toBeVisible();
  await expect(page.getByText(/Nén hình bằng|Lấy hình thẳng/)).toHaveCount(0);
  await openViewer(page, mock);
  await expect(page.getByLabel('Độ nét')).toBeVisible();
  await expect(page.getByText(/Nén (hình )?bằng/)).toHaveCount(0);
});

test('everybody chooses how this browser decodes and the first quality', async ({ page, mock }) => {
  await login(page);
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  await expect(page.getByRole('heading', { name: 'Trình duyệt này' })).toBeVisible();
  const decoder = page.getByRole('group', { name: 'Giải mã hình bằng' });
  await expect(decoder.getByLabel('CPU và RAM')).toBeChecked();
  await decoder.getByLabel('Card đồ họa').check();
  await page.getByLabel('Độ nét khi mở máy').selectOption('Tiết kiệm (360p, 30 FPS)');
  await page.reload();
  await expect(decoder.getByLabel('Card đồ họa')).toBeChecked();
  await openViewer(page, mock);
  expect((await mock.sent('hello'))[0]).toMatchObject({ preset: 0, encoder: 0 });
});

test('Full HD preset choices persist in browser settings', async ({ page, mock }) => {
  await login(page);
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  await page.getByLabel('Độ nét khi mở máy').selectOption('Full HD (1080p, 30 FPS)');
  await page.reload();
  await expect(page.getByLabel('Độ nét khi mở máy')).toHaveValue('3');
  await openViewer(page, mock);
  expect((await mock.sent('hello'))[0]).toMatchObject({ preset: 3, encoder: 0 });
});

test('hides the host program panel in a normal browser', async ({ page }) => {
  await login(page, 'chu');
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  await expect(page.getByRole('heading', { name: 'Chương trình host' })).toHaveCount(0);
});

test('shows and drives the host program panel inside WebView2', async ({ page }) => {
  await page.addInitScript(() => {
    const commands: string[] = [];
    let autostart = false;
    const webview = Object.assign(new EventTarget(), {
      postMessage(command: string) {
        commands.push(command);
        if (command === 'state' || command === 'autostart') {
          if (command === 'autostart') autostart = !autostart;
          const event = new MessageEvent('message', { data: { autostart } });
          queueMicrotask(() => webview.dispatchEvent(event));
        }
      },
    });
    Object.assign(window, {
      hostCommands: commands,
      chrome: { webview },
    });
  });

  await login(page, 'khach');
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  const panel = page.getByRole('region', { name: 'Chương trình host' });
  await expect(panel).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Cửa sổ này' })).toBeVisible();

  const toggle = panel.getByLabel('Tự chạy cùng Windows');
  await expect(toggle).toBeEnabled();
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  await expect(toggle).toBeChecked();

  await panel.getByRole('button', { name: 'Mở bằng trình duyệt' }).click();
  await panel.getByRole('button', { name: 'Mở thư mục log' }).click();
  await panel.getByRole('button', { name: 'Tạo quản trị viên' }).click();

  await panel.getByRole('button', { name: 'Tắt host' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Tắt host?');
  await dialog.getByRole('button', { name: 'Không, quay lại' }).click();
  await expect(dialog).toBeHidden();

  const readCommands = () =>
    page.evaluate(() => (window as unknown as { hostCommands: string[] }).hostCommands);
  expect(await readCommands()).toEqual(['state', 'autostart', 'browser', 'logs', 'admin']);

  await panel.getByRole('button', { name: 'Tắt host' }).click();
  await dialog.getByRole('button', { name: 'Tắt host' }).click();
  await expect
    .poll(readCommands)
    .toEqual(['state', 'autostart', 'browser', 'logs', 'admin', 'stop']);
});

test('switches between dark and system theme', async ({ page }) => {
  await login(page);
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  const theme = page.getByRole('group', { name: 'Giao diện' });
  const html = page.locator('html');
  const bodyBg = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);

  await theme.getByLabel('Tối').check();
  await expect(html).toHaveAttribute('data-theme', 'dark');
  expect(await bodyBg()).toBe('rgb(16, 24, 34)');

  await page.reload();
  await expect(html).toHaveAttribute('data-theme', 'dark');
  await expect(theme.getByLabel('Tối')).toBeChecked();
  expect(await bodyBg()).toBe('rgb(16, 24, 34)');

  await page.emulateMedia({ colorScheme: 'dark' });
  await theme.getByLabel('Theo hệ thống').check();
  await expect(html).not.toHaveAttribute('data-theme');
  expect(await bodyBg()).toBe('rgb(16, 24, 34)');
});

test.describe('a page whose code does not load', () => {
  test.use({ expectedError: /dynamically imported module|module script/ });

  test('a tab from before a new build loads the page anew', async ({ page }) => {
    await login(page);
    let stale = 1;
    // The host answers with the app itself for files it does not have.
    await page.route('**/chunk-*.js', (route) =>
      stale-- > 0
        ? route.fulfill({ contentType: 'text/html', body: '<!doctype html>' })
        : route.continue(),
    );
    await page.getByRole('link', { name: 'Cài đặt' }).click();
    await expect(page.getByRole('heading', { name: 'Trình duyệt này' })).toBeVisible();
  });

  test('the open app stays while the host is off', async ({ page }) => {
    await login(page);
    const before = page.url();
    await page.route('**/*', (route) => route.abort());
    await page.getByRole('link', { name: 'Cài đặt' }).click();
    await page.waitForTimeout(500);
    expect(page.url()).toBe(before);
    await expect(page.getByRole('link', { name: 'Cài đặt' })).toBeVisible();
  });
});

test('changes the password and says when the old one is wrong', async ({ page }) => {
  await login(page);
  await page.getByRole('link', { name: 'Cài đặt' }).click();
  const fill = async (current: string, next: string, again: string) => {
    await page.getByLabel('Mật khẩu hiện tại').fill(current);
    await page.getByLabel('Mật khẩu mới', { exact: true }).fill(next);
    await page.getByLabel('Nhập lại mật khẩu mới').fill(again);
    await page.getByRole('button', { name: 'Đổi mật khẩu' }).click();
  };
  await fill('mat-khau-test', 'mat-khau-moi-1', 'mat-khau-moi-2');
  await expect(page.getByText('Hai lần nhập mật khẩu mới không giống nhau.')).toBeVisible();
  await fill('sai', 'mat-khau-moi-1', 'mat-khau-moi-1');
  await expect(page.getByText('Mật khẩu hiện tại không đúng.')).toBeVisible();
  await fill('mat-khau-test', 'mat-khau-moi-1', 'mat-khau-moi-1');
  await expect(page.getByText('Đã đổi mật khẩu.')).toBeVisible();
  await expect(page.getByLabel('Mật khẩu hiện tại')).toHaveValue('');
});
