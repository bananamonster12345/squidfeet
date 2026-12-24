import { expect, test, type Page } from '@playwright/test';

// Runs in order against a new install. scripts/acceptance.sh prepares it.
test.describe.configure({ mode: 'serial' });

const PASSWORD = 'an acceptance password';
const NEW_PASSWORD = 'another acceptance password';
const shot = (page: Page, name: string) =>
  process.env.SCREENSHOTS ? page.screenshot({ path: `${process.env.SCREENSHOTS}/${name}.png`, fullPage: true }) : null;

let problems: string[];
test.beforeEach(({ page }) => {
  problems = [];
  page.on('console', (m) => { if (m.type() === 'error' && !m.text().startsWith('Failed to load resource')) problems.push(m.text()); });
  page.on('pageerror', (e) => problems.push(e.message));
});
test.afterEach(() => expect(problems).toEqual([]));

async function signIn(page: Page, password: string) {
  await page.goto('/');
  await page.getByLabel('Username').fill('owner');
  await page.getByLabel('Password').fill(password);
  await page.getByRole('button', { name: 'Sign in' }).click();
}

test('after a restore, the restored account works and old sessions do not', async ({ page }) => {
  test.skip(!process.env.E2E_RESTORED);
  await signIn(page, NEW_PASSWORD);
  await page.getByRole('link', { name: 'Activity', exact: true }).click();
  await expect(page.getByText('Backup restored')).toBeVisible();
  await page.getByRole('link', { name: 'Settings' }).click();
  await expect(page.getByText('(this browser)')).toBeVisible();
  await expect(page.getByRole('button', { name: 'End session' })).toHaveCount(0);
});

test.describe('new install', () => {
  test.skip(!!process.env.E2E_RESTORED);

  test('create the owner with the setup code', async ({ page }) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { name: 'Create the owner account' })).toBeVisible();
    await shot(page, 'setup');
    await page.getByLabel('Setup code').fill('wrong');
    await page.getByLabel('Your name').fill('Test Owner');
    await page.getByLabel('Username').fill('owner');
    await page.getByLabel('Password').fill(PASSWORD);
    await page.getByRole('button', { name: 'Create account' }).click();
    await expect(page.getByRole('alert')).toContainText('setup code does not match');
    await page.getByLabel('Setup code').fill(process.env.SETUP_CODE!);
    await page.getByRole('button', { name: 'Create account' }).click();
    await expect(page.getByRole('heading', { name: '1 check needs attention' })).toBeVisible();
    await expect(page.getByText('docker compose run --rm backup')).toBeVisible();
    await shot(page, 'overview');
  });

  test('every page opens, also from its address, and nothing overflows on a phone', async ({ page }) => {
    await signIn(page, PASSWORD);
    await expect(page.getByRole('heading', { level: 1 })).toContainText('check');
    for (const [name, path] of [['Activity', '/activity'], ['Settings', '/settings'], ['Overview', '/']] as const) {
      await page.getByRole('link', { name, exact: true }).click();
      await expect(page).toHaveURL(path);
      await page.reload();
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    }
    await page.setViewportSize({ width: 360, height: 740 });
    for (const path of ['/', '/activity', '/settings']) {
      await page.goto(path);
      await expect(page.getByRole('heading', { level: 2 }).first()).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), path).toBeLessThanOrEqual(0);
    }
    await shot(page, 'phone-settings');
    await page.goto('/nope');
    await expect(page.getByRole('heading', { name: 'Page not found' })).toBeVisible();
  });

  test('change the name and password, and end another session', async ({ page, browser }) => {
    const other = await browser.newPage();
    await signIn(other, PASSWORD);
    await expect(other.getByRole('heading', { level: 1 })).toContainText('check');
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Settings' }).click();
    await page.getByLabel('Your name').fill('Renamed Owner');
    await page.getByRole('button', { name: 'Save name' }).click();
    await expect(page.getByRole('banner')).toContainText('Renamed Owner');

    const end = page.getByRole('button', { name: 'End session' });
    const before = await end.count();
    await shot(page, 'settings');
    await end.first().click();
    await expect(end).toHaveCount(before - 1);
    await other.goto('/');
    await expect(other.getByRole('heading', { name: 'Sign in' })).toBeVisible();

    await page.getByLabel('Current password').fill(PASSWORD);
    await page.getByLabel('New password').fill('short');
    await page.getByRole('button', { name: 'Change password' }).click();
    await expect(page.getByText('Use at least 12 characters.')).toBeVisible();
    await page.getByLabel('New password').fill(NEW_PASSWORD);
    await page.getByRole('button', { name: 'Change password' }).click();
    await expect(page.getByText('Password changed.')).toBeVisible();
    await expect(end).toHaveCount(0);
    await page.getByRole('link', { name: 'Activity', exact: true }).click();
    await expect(page.getByText('Password changed')).toBeVisible();
    await shot(page, 'activity');
    await page.getByRole('button', { name: 'Sign out' }).click();
    await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible();
  });

  test('repeated wrong passwords are blocked', async ({ page }) => {
    await page.goto('/');
    await page.getByLabel('Username').fill('owner');
    for (let i = 0; i < 6; i++) {
      await page.getByLabel('Password').fill('wrong');
      const answer = page.waitForResponse('**/api/auth/login');
      await page.getByRole('button', { name: 'Sign in' }).click();
      expect((await answer).status()).toBe(i < 5 ? 401 : 429);
    }
    await expect(page.getByRole('alert')).toContainText('Too many attempts');
    await shot(page, 'login-blocked');
  });
});
