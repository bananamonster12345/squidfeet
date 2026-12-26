import { execFileSync } from 'node:child_process';
import { expect, test, type Page } from '@playwright/test';

// Runs in order against a new install. scripts/acceptance.sh prepares it.
test.describe.configure({ mode: 'serial' });

const PASSWORD = 'an acceptance password';
const NEW_PASSWORD = 'another acceptance password';
const SECRET = process.env.E2E_SECRET ?? 'planted-secret-for-a-local-test';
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
  // The credential can be decrypted, because the master key was restored too.
  await page.getByRole('link', { name: 'Workflows', exact: true }).click();
  await page.getByRole('link', { name: 'With a login' }).click();
  await page.getByRole('button', { name: 'Run', exact: true }).click();
  await expect(page.locator('main header').getByText('Done')).toBeVisible();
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
    for (const [name, path] of [['Workflows', '/workflows'], ['Runs', '/runs'], ['Credentials', '/credentials'], ['Activity', '/activity'], ['Settings', '/settings'], ['Overview', '/']] as const) {
      await page.getByRole('link', { name, exact: true }).click();
      await expect(page).toHaveURL(path);
      await page.reload();
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    }
    await page.setViewportSize({ width: 360, height: 740 });
    for (const path of ['/', '/workflows', '/runs', '/credentials', '/activity', '/settings']) {
      await page.goto(path);
      await expect(page.getByRole('heading', { level: 2 }).first()).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), path).toBeLessThanOrEqual(0);
    }
    await shot(page, 'phone-settings');
    await page.goto('/nope');
    await expect(page.getByRole('heading', { name: 'Page not found' })).toBeVisible();
  });

  test('draw a workflow, run it and approve it', async ({ page }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Name').fill('Check a salary');
    await page.getByRole('button', { name: 'Create workflow' }).click();

    const canvas = page.getByRole('region', { name: 'Canvas' });
    const node = (id: string) => canvas.locator(`[data-id="${id}"]`);
    const panel = page.getByRole('complementary', { name: 'Step settings' });
    const add = (name: string) => page.getByRole('group', { name: 'Add a step' }).getByRole('button', { name }).click();
    await node('start').click();
    await panel.getByLabel('Input data').fill('{ "company": "Example Pte Ltd", ');
    await expect(panel.getByText('not valid JSON')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Save and run' })).toBeDisabled();
    await panel.getByLabel('Input data').fill('{ "company": "Example Pte Ltd", "salary": 6000 }');
    // Each new step is connected to the selected one.
    await add('Condition');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(panel.getByRole('alert')).toHaveText('Enter a test.');
    await panel.getByLabel('Test').fill('input.salary >= 5000');
    await add('Approval');
    await panel.getByLabel('Question').fill('Apply to {{ input.company }}?');
    await add('Set data');
    await panel.getByLabel('Name of field 1').fill('note');
    await panel.getByLabel('Value of field 1').fill('{{ input.company }} pays {{ steps.condition_1.salary }}');
    await node('condition_1').click();
    await add('Delay');
    await panel.getByLabel('Unit').selectOption('hours');
    // Connect with the mouse as well: from the delay to a join, which also receives the approved branch.
    await add('Join');
    const from = await node('set_1').locator('.source').boundingBox();
    const to = await node('join_1').locator('.target').boundingBox();
    await page.mouse.move(from!.x + from!.width / 2, from!.y + from!.height / 2);
    await page.mouse.down();
    await page.mouse.move(to!.x + to!.width / 2, to!.y + to!.height / 2, { steps: 8 });
    await page.mouse.up();
    await expect(canvas.locator('.react-flow__edge')).toHaveCount(6);
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByText('Saved', { exact: true })).toBeVisible();
    await shot(page, 'editor');
    await page.reload();
    await expect(page.getByRole('heading', { name: 'Ready to run', exact: true })).toBeVisible();
    await expect(canvas.locator('.react-flow__edge')).toHaveCount(6);

    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page).toHaveURL(/\/runs\//);
    const details = page.getByRole('complementary', { name: 'Step details' });
    await expect(details.getByText('Apply to Example Pte Ltd?')).toBeVisible();
    await shot(page, 'run-approval');
    await details.getByRole('button', { name: 'Approve' }).click();
    await expect(page.locator('main header').getByText('Done')).toBeVisible();
    await details.getByRole('button', { name: /Set data/ }).click();
    await expect(details.getByLabel('Output')).toContainText('Example Pte Ltd pays 6000');
    await node('delay_1').click();
    await expect(details).toContainText('took another branch');
    await shot(page, 'run-done');
    await page.getByRole('link', { name: 'Runs', exact: true }).click();
    await expect(page.getByRole('listitem').filter({ hasText: 'Check a salary' })).toContainText('Done');

    await page.setViewportSize({ width: 360, height: 740 });
    await page.getByRole('link', { name: 'Check a salary' }).click();
    await page.getByRole('link', { name: 'Edit workflow' }).click();
    await expect(page.getByRole('heading', { name: 'Ready to run', exact: true })).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
    await shot(page, 'phone-editor');
  });

  test('a webhook and a schedule start runs, and an HTTP step reaches only what it may', async ({ page, request }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Name').fill('Automatic');
    await page.getByRole('button', { name: 'Create workflow' }).click();
    const canvas = page.getByRole('region', { name: 'Canvas' });
    const node = (id: string) => canvas.locator(`[data-id="${id}"]`);
    const panel = page.getByRole('complementary', { name: 'Step settings' });
    const add = (name: string) => page.getByRole('group', { name: 'Add a step' }).getByRole('button', { name }).click();

    await node('start').click();
    await panel.getByLabel('Runs start').selectOption('webhook');
    await add('HTTP request');
    await panel.getByLabel('Address').fill('{{ trigger.body.base }}/api/health/ready');
    await panel.getByLabel('After a failure').selectOption('continue');
    await expect(node('http_1')).toContainText('error');
    await add('Set data');
    await panel.getByLabel('Name of field 1').fill('status');
    await panel.getByLabel('Value of field 1').fill('{{ input.status }}');
    await node('http_1').click();
    await add('Set data');
    await panel.getByLabel('Name of field 1').fill('problem');
    await panel.getByLabel('Value of field 1').fill('{{ input.error }}');
    await page.getByRole('button', { name: 'Turn on' }).click();
    const address = await page.getByRole('status').locator('code').innerText();
    await expect(page.getByText('On, version 1')).toBeVisible();
    await shot(page, 'webhook');

    const details = page.getByRole('complementary', { name: 'Step details' });
    for (const [base, step, expected] of [
      [process.env.E2E_ALLOWED!, 'set_1', '200'],
      [process.env.E2E_BLOCKED!, 'set_2', 'private network'],
    ] as const) {
      const answer = await request.post(address, { data: { base } });
      expect(answer.status()).toBe(202);
      await page.goto(`/runs/${(await answer.json()).run}`);
      await expect(page.locator('main header')).toContainText('started by webhook');
      await expect(page.locator('main header').getByText('Done')).toBeVisible();
      await node(step).click();
      await expect(details.getByLabel('Output')).toContainText(expected);
    }
    await node('http_1').click();
    await expect(details.getByRole('alert')).toContainText('ALLOWED_PRIVATE_HOSTS');
    await shot(page, 'run-error-path');

    await page.getByRole('link', { name: 'Edit workflow' }).click();
    await node('start').click();
    await panel.getByLabel('Runs start').selectOption('schedule');
    await panel.getByLabel('How often').selectOption('weekdays');
    await panel.getByLabel('Time', { exact: true }).fill('08:30');
    await panel.getByLabel('Time zone').fill('Asia/Singapore');
    await node('http_1').click();
    await panel.getByLabel('Address').fill(`${process.env.E2E_ALLOWED}/api/health/ready`);
    await page.getByRole('button', { name: 'Update active version' }).click();
    await expect(page.getByText(/On, version 2, next run/)).toBeVisible();
    await node('start').click();
    await expect(panel.getByLabel('How often')).toHaveValue('weekdays');
    await shot(page, 'schedule');
    expect((await request.post(address, { data: {} })).status()).toBe(404);

    // The real clock: a schedule for every minute starts within a minute.
    test.setTimeout(120_000);
    await panel.getByLabel('How often').selectOption('minutes');
    await panel.getByLabel('Minutes').selectOption('1');
    await page.getByRole('button', { name: 'Update active version' }).click();
    await expect(page.getByText(/On, version 3, next run/)).toBeVisible();
    await page.getByRole('link', { name: 'Runs', exact: true }).click();
    await expect(page.getByRole('listitem').filter({ hasText: 'started by schedule' }).first()).toContainText('Done', { timeout: 70_000 });
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByRole('link', { name: 'Automatic' }).click();
    await page.getByRole('button', { name: 'Turn off' }).click();
    await expect(page.getByRole('button', { name: 'Turn on' })).toBeVisible();
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByRole('link', { name: 'Automatic' })).toHaveCount(0);
  });

  test('a run can be stopped', async ({ page }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByRole('link', { name: 'Check a salary' }).click();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await page.getByRole('button', { name: 'Stop run' }).click();
    await expect(page.locator('main header').getByText('Stopped')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Approve' })).toHaveCount(0);
  });

  test('an AI app builds and runs a workflow with an access key', async ({ page, request }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Settings' }).click();
    await page.getByLabel('Name of the app').fill('Test app');
    await page.getByLabel('Look, run and build').check();
    await page.getByRole('button', { name: 'Create access key' }).click();
    const key = await page.getByRole('status').locator('code').first().innerText();
    expect(key).toMatch(/^sqf_[0-9a-f]{64}$/);
    await shot(page, 'access-key');

    const post = (name: string, args: object) =>
      request.post('/mcp', { headers: { authorization: `Bearer ${key}` }, data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } } });
    const tool = async (name: string, args: object) => {
      const { result } = await (await post(name, args)).json();
      expect(result.isError, result.content[0].text).toBe(false);
      return JSON.parse(result.content[0].text);
    };
    const definition = {
      nodes: [
        { id: 'start', name: 'Start', type: 'manual', config: { input: { city: 'Singapore' } } },
        { id: 'greet', name: 'Greet', type: 'set', config: { fields: [{ name: 'text', value: 'Hello {{ input.city }}' }] } },
        { id: 'ask', name: 'Ask', type: 'approval', config: { message: 'Send “{{ input.text }}”?' } },
      ],
      edges: [{ from: 'start', output: 'main', to: 'greet' }, { from: 'greet', output: 'main', to: 'ask' }],
    };
    const { id } = await tool('create_workflow', { name: 'Built by an AI app', definition });
    const { run, steps } = await tool('run_workflow', { workflow: id });
    expect(steps[1].output).toEqual({ text: 'Hello Singapore' });
    expect(run.status).toBe('waiting');

    // The person sees it on the canvas and decides.
    await page.goto(`/runs/${run.id}`);
    await expect(page.locator('main header')).toContainText('started by an AI app');
    await shot(page, 'run-by-ai');
    await page.getByRole('region', { name: 'Canvas' }).locator('[data-id="ask"]').click();
    await page.getByRole('button', { name: 'Approve' }).click();
    await expect(page.locator('main header').getByText('Done')).toBeVisible();
    await page.getByRole('link', { name: 'Activity', exact: true }).click();
    await expect(page.getByText('by the AI app “Test app”').first()).toBeVisible();

    await page.getByRole('link', { name: 'Settings' }).click();
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete the key Test app' }).click();
    await expect(page.getByRole('list', { name: 'Access keys' })).toHaveCount(0);
    expect((await post('list_runs', {})).status()).toBe(401);
    await page.goto(`/workflows/${id}`);
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByRole('link', { name: 'Built by an AI app' })).toHaveCount(0);
  });

  test('unsaved changes are protected', async ({ page, browser }) => {
    const other = await browser.newPage();
    await signIn(other, PASSWORD);
    await signIn(page, PASSWORD);
    for (const p of [page, other]) {
      await p.getByRole('link', { name: 'Workflows', exact: true }).click();
      await p.getByRole('link', { name: 'Check a salary' }).click();
      await expect(p.getByText('Saved', { exact: true })).toBeVisible();
    }
    await other.getByLabel('Workflow name').fill('Changed elsewhere');
    await other.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(other.getByText('Saved', { exact: true })).toBeVisible();

    await page.getByLabel('Workflow name').fill('Lost?');
    page.once('dialog', (d) => d.dismiss());
    await page.getByRole('link', { name: 'Overview' }).click();
    await expect(page.getByLabel('Workflow name')).toHaveValue('Lost?');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByRole('alert')).toContainText('changed in another window');
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Reload' }).click();
    await expect(page.getByLabel('Workflow name')).toHaveValue('Changed elsewhere');
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByText('No workflows yet')).toBeVisible();
  });

  // The Rust tests stop the worker at each point of its code. This test kills the real process.
  test('runs survive a killed server', async ({ page }) => {
    test.skip(!process.env.COMPOSE_PROJECT_NAME, 'needs the Docker installation of scripts/acceptance.sh');
    test.setTimeout(180_000);
    const compose = (...args: string[]) => execFileSync('docker', ['compose', ...args], { stdio: 'pipe' });
    await signIn(page, PASSWORD);
    await expect(page.getByRole('heading', { level: 1 })).toContainText('check');
    const call = async (method: string, path: string, data?: unknown) => {
      const answer = await page.request.fetch(`/api${path}`, { method, data, headers: { origin: process.env.E2E_URL! } });
      expect(answer.ok(), `${method} ${path}: ${await answer.text()}`).toBe(true);
      return answer.json();
    };
    const STEPS = 100, RUNS = 40;
    const position = { x: 0, y: 0 };
    const ids = ['start', ...Array.from({ length: STEPS }, (_, i) => `n${i + 1}`)];
    const nodes: object[] = ids.map((id, i) => i
      ? { id, name: id, position, type: 'set', config: { fields: [{ name: 'n', value: '{{ input.n + 1 }}' }] } }
      : { id, name: id, position, type: 'manual', config: { input: { n: 0 } } });
    nodes.push({ id: 'ask', name: 'ask', position, type: 'approval', config: { message: 'Reached {{ input.n }}' } });
    const edges = [...ids.slice(1), 'ask'].map((to, i) => ({ from: ids[i], output: 'main', to }));
    const { id } = await call('POST', '/workflows', { name: 'Killed' });
    await call('PUT', `/workflows/${id}`, { name: 'Killed', revision: 1, definition: { schemaVersion: 1, nodes, edges } });
    const { id: alone } = await call('POST', `/workflows/${id}/runs`);
    await expect.poll(async () => (await call('GET', `/runs/${alone}`)).run.status).toBe('waiting');
    const { steps } = await call('GET', `/runs/${alone}`);
    const last = steps.find((s: { nodeId: string }) => s.nodeId === `n${STEPS}`);
    console.log(`${((Date.parse(last.finishedAt) - Date.parse(steps[0].startedAt)) / STEPS).toFixed(1)} ms for each step of a single run`);
    for (let i = 1; i < RUNS; i++) await call('POST', `/workflows/${id}/runs`);

    const runs = async () => (await call('GET', `/runs?workflow=${id}`)) as { id: string; status: string }[];
    let kills = 0;
    for (; kills < 5 && (await runs()).some((r) => r.status === 'running'); kills++) {
      compose('kill', 'app');
      compose('up', '-d', '--wait', '--no-build', 'app');
      await page.waitForTimeout(300);
    }
    // A step that was cut off continues when its lease of 30 seconds ends.
    await expect.poll(async () => (await runs()).filter((r) => r.status === 'waiting').length, { timeout: 90_000, intervals: [2000] }).toBe(RUNS);
    let interrupted = 0;
    for (const run of await runs()) {
      const detail = await call('GET', `/runs/${run.id}`);
      const ask = detail.steps.find((s: { nodeId: string }) => s.nodeId === 'ask');
      expect(ask.question).toBe(`Reached ${STEPS}`);
      const outcomes: string[] = detail.attempts.map((a: { outcome: string }) => a.outcome);
      expect(outcomes.filter((o) => o === 'completed')).toHaveLength(STEPS + 2);
      interrupted += outcomes.filter((o) => o === 'interrupted').length;
      await call('POST', `/runs/${run.id}/steps/ask/decision`, { approve: true, contentHash: ask.contentHash });
    }
    expect((await runs()).every((r) => r.status === 'succeeded')).toBe(true);
    console.log(`${kills} kills, ${RUNS * (STEPS + 2)} steps, ${interrupted} attempts interrupted, every step completed once`);
    expect(kills).toBeGreaterThan(1);
    await call('DELETE', `/workflows/${id}`);
  });

  test('a stored credential is used only where it was allowed, and is never shown', async ({ page }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Credentials' }).click();
    await page.getByRole('button', { name: 'Add credential' }).click();
    const base = new URL(process.env.E2E_ALLOWED!);
    await page.getByLabel('Name', { exact: true }).fill('Acceptance service');
    await page.getByLabel('How the service expects it').selectOption('Key in a header');
    await page.getByLabel('Name of the header').fill('X-Api-Key');
    await page.getByLabel('Key', { exact: true }).fill('short');
    await page.getByLabel('Only for these hosts').fill('*.example.com');
    await page.getByRole('button', { name: 'Store credential' }).click();
    await expect(page.getByText('Use at least 6 characters.')).toBeVisible();
    await expect(page.getByText('Enter only hosts')).toBeVisible();
    await page.getByLabel('Key', { exact: true }).fill(SECRET);
    await page.getByLabel('Only for these hosts').fill(base.host);
    await page.getByRole('button', { name: 'Store credential' }).click();
    await expect(page.getByText('No workflow may use it yet.')).toBeVisible();

    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Name').fill('With a login');
    await page.getByRole('button', { name: 'Create workflow' }).click();
    const canvas = page.getByRole('region', { name: 'Canvas' });
    const panel = page.getByRole('complementary', { name: 'Step settings' });
    await canvas.locator('[data-id="start"]').click();
    await page.getByRole('group', { name: 'Add a step' }).getByRole('button', { name: 'HTTP request' }).click();
    await panel.getByLabel('Address').fill(`${process.env.E2E_ALLOWED}/api/health/ready`);
    await panel.getByLabel('Credential').selectOption('Acceptance service');
    await page.getByRole('button', { name: 'Save and run' }).click();
    await expect(page.getByText('nobody has allowed this workflow to use it')).toBeVisible();
    await shot(page, 'credential-not-allowed');
    await panel.getByRole('button', { name: 'Allow this workflow to use it' }).click();
    await expect(panel.getByText('Allowed for this workflow.')).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(page.locator('main header').getByText('Done')).toBeVisible();
    await canvas.locator('[data-id="http_1"]').click();
    await page.getByRole('complementary', { name: 'Step details' }).locator('summary').click();
    await expect(page.getByText('With the credential “Acceptance service”')).toBeVisible();
    await shot(page, 'credential-run');
    expect(await page.content()).not.toContain(SECRET);

    await page.getByRole('link', { name: 'Credentials' }).click();
    await expect(page.getByRole('list', { name: 'Workflows that may use Acceptance service' })).toContainText('With a login');
    await shot(page, 'credentials');
    await page.getByRole('button', { name: 'Replace Acceptance service' }).click();
    await expect(page.getByLabel('Key', { exact: true })).toHaveValue('');
    await page.getByRole('button', { name: 'Cancel' }).click();
    // The workflow stays, because the restored installation runs it again.
  });

  test('a step uses a tool of another MCP server', async ({ page }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Name').fill('Uses a tool');
    await page.getByRole('button', { name: 'Create workflow' }).click();
    const canvas = page.getByRole('region', { name: 'Canvas' });
    const panel = page.getByRole('complementary', { name: 'Step settings' });
    await canvas.locator('[data-id="start"]').click();
    await panel.getByLabel('Input data').fill('{ "city": "Singapore" }');
    await page.getByRole('group', { name: 'Add a step' }).getByRole('button', { name: 'MCP tool' }).click();
    const connect = panel.getByRole('button', { name: 'Connect and show tools' });
    await panel.getByLabel('Address of the MCP server').fill(process.env.E2E_BLOCKED!);
    await connect.click();
    await expect(panel.getByRole('alert')).toContainText('ALLOWED_PRIVATE_HOSTS');
    await panel.getByLabel('Address of the MCP server').fill(process.env.E2E_TOOLS!);
    await connect.click();
    await panel.getByRole('combobox', { name: 'Tool' }).selectOption('Search jobs');
    await panel.getByLabel('city', { exact: true }).fill('{{ input.city }}');
    await panel.getByLabel('limit (optional)').fill('two');
    await expect(panel.getByText('Enter a value of the type integer')).toBeVisible();
    await panel.getByLabel('limit (optional)').fill('2');
    await shot(page, 'mcp-step');
    await page.getByRole('button', { name: 'Save and run' }).click();
    await expect(page.locator('main header').getByText('Done')).toBeVisible();
    await canvas.locator('[data-id="mcp_1"]').click();
    const details = page.getByRole('complementary', { name: 'Step details' });
    await expect(details.getByLabel('Output')).toContainText('"title": "Engineer 2"');
    await expect(details.getByLabel('Output')).toContainText('"city": "Singapore"');
    await shot(page, 'mcp-step-run');
    await page.getByRole('link', { name: 'Edit workflow' }).click();
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByRole('link', { name: 'Uses a tool' })).toHaveCount(0);
  });

  test('a loop runs once for each item, a run is repeated, and a workflow is copied as a file', async ({ page }) => {
    await signIn(page, PASSWORD);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Name').fill('Rate each job');
    await page.getByRole('button', { name: 'Create workflow' }).click();
    const canvas = page.getByRole('region', { name: 'Canvas' });
    const node = (id: string) => canvas.locator(`[data-id="${id}"]`);
    const panel = page.getByRole('complementary', { name: 'Step settings' });
    const details = page.getByRole('complementary', { name: 'Step details' });
    const status = page.locator('main header');
    const add = (name: string) => page.getByRole('group', { name: 'Add a step' }).getByRole('button', { name }).click();
    await node('start').click();
    await panel.getByLabel('Input data').fill('[{ "title": "Engineer", "pay": 6000 }, { "title": "Analyst" }, { "title": "Designer", "pay": 5000 }]');
    await add('Loop');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(panel.getByRole('alert')).toContainText('Connect a step to “each”');
    await panel.getByLabel('List').fill('{{ input }}');
    await add('Set data');
    await expect(panel.getByText('loop.index', { exact: true })).toBeVisible();
    await panel.getByLabel('Name of field 1').fill('text');
    await panel.getByLabel('Value of field 1').fill('{{ loop.index + 1 }}. {{ input.title }}: {{ input.pay * 12 }}');
    await node('loop_1').click();
    await add('Approval');
    await panel.getByLabel('Question').fill('Keep {{ input.count }} jobs?');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByText('Saved', { exact: true })).toBeVisible();
    await shot(page, 'loop-editor');
    const editor = page.url();

    // The second job has no pay.
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(status.getByText('Failed')).toBeVisible();
    await expect(details.getByRole('alert')).toContainText('Item 2 of 3: Field “text”');
    await details.getByRole('link', { name: 'Item 2' }).click();
    await expect(page.getByRole('link', { name: 'Item 2 of “Loop”, go up' })).toBeVisible();
    await expect(details.getByLabel('Input')).toContainText('Analyst');
    await expect(canvas.locator('.react-flow__node')).toHaveCount(2);
    await page.getByRole('link', { name: 'go up' }).click();
    const failed = page.url();

    await page.goto(editor);
    await node('set_1').click();
    await panel.getByLabel('Value of field 1').fill('{{ loop.index + 1 }}. {{ input.title }}: {{ input.pay | default(0) * 12 }}');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByText('Saved', { exact: true })).toBeVisible();
    await page.goto(failed);
    await details.getByRole('button', { name: 'Run again from here' }).click();
    await details.getByLabel('Use the workflow as it is saved now').check();
    await shot(page, 'run-again');
    await details.getByRole('button', { name: 'Start the new run' }).click();
    await expect(details.getByText('Keep 3 jobs?')).toBeVisible();
    await expect(details.getByLabel('Data that continues')).toContainText('2. Analyst: 0');
    await details.getByRole('button', { name: 'Approve' }).click();
    await expect(status.getByText('Done')).toBeVisible();
    await node('start').click();
    await expect(details).toContainText('taken over from the earlier run');
    await node('set_1').click();
    await expect(details.getByRole('link', { name: 'Item 3' })).toContainText('Done');
    await shot(page, 'loop-run');

    await page.getByRole('link', { name: 'Edit workflow' }).click();
    const waiting = page.waitForEvent('download');
    await page.getByRole('button', { name: 'Export to a file' }).click();
    const download = await waiting;
    expect(download.suggestedFilename()).toBe('Rate-each-job.squidfeet.json');
    const file = await download.path();
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await page.getByLabel('Workflow file').setInputFiles({ name: 'other.json', mimeType: 'application/json', buffer: Buffer.from('{}') });
    await expect(page.getByRole('alert')).toHaveText('This is not a workflow file of Squidfeet.');
    await page.getByLabel('Workflow file').setInputFiles(file);
    await expect(page.getByRole('heading', { name: 'Ready to run', exact: true })).toBeVisible();
    expect(page.url()).not.toBe(editor);
    await expect(canvas.locator('.react-flow__node')).toHaveCount(4);
    await page.getByRole('link', { name: 'Workflows', exact: true }).click();
    await expect(page.getByRole('link', { name: 'Rate each job' })).toHaveCount(2);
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
