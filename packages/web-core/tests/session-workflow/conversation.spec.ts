import { expect, test } from '@playwright/test';
import type { SessionDraft } from '../../src/features/workflow/model/sessionDraft';
import type { Page } from '@playwright/test';

async function expectSummaryAboveInput(page: Page) {
  const summary = page.locator(
    '[data-chatbox-container] .session-workflow-toolbar'
  );
  await expect(summary).toBeVisible();
  const bar = (await summary.boundingBox())!;
  const input = (await page
    .getByRole('textbox', { name: 'Chat' })
    .boundingBox())!;
  expect(bar.x).toBeCloseTo(input.x);
  expect(bar.width).toBeCloseTo(input.width);
  const gap = input.y - bar.y - bar.height;
  expect(gap).toBeGreaterThanOrEqual(0);
  expect(gap).toBeLessThanOrEqual(8);
  expect(
    await summary.evaluate(
      (element) => element.scrollWidth <= element.clientWidth
    )
  ).toBe(true);
}

test('an empty draft stays invisible and a bound run refreshes without opening a canvas', async ({
  page,
}) => {
  let runReads = 0;
  const posts: string[] = [];
  await page.route('**/api/**', async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (route.request().method() === 'POST') posts.push(path);
    const respond = (data: unknown) =>
      route.fulfill({ json: { success: true, data } });
    if (path.endsWith('/S1/draft'))
      return respond({
        draftId: 'empty',
        revision: 0,
        nodes: [],
        edges: [],
        goal: '',
        executors: [],
        missing: [],
      });
    if (path.endsWith('/S2/context'))
      return respond({
        main_session_id: 'S2',
        workspace_id: 'workspace',
        project_id: 'project',
        latest_run_id: 'R2',
        workflow_name: 'Orders',
      });
    if (path.endsWith('/workflow-runs/R2'))
      return route.fulfill({
        json: {
          id: 'R2',
          status: ++runReads === 1 ? 'running' : 'succeeded',
          nodes: [],
        },
      });
    return respond(null);
  });
  await page.route('https://fonts.googleapis.com/**', (route) => route.abort());
  const emptyRead = page.waitForResponse(
    (response) => response.url().endsWith('/S1/draft'),
    { timeout: 25000 }
  );
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await emptyRead;
  const summary = page.locator('.session-workflow-toolbar');
  await expect(summary).toHaveCount(0);
  await page.getByRole('button', { name: 'S1' }).click();
  await expect(summary).toContainText('Orders');
  await expect(summary).toContainText('Running');
  await expectSummaryAboveInput(page);
  await expect(
    summary.getByRole('button', { name: 'Run details' })
  ).toBeVisible();
  await expect(summary).toContainText(/Succeeded|Completed/, {
    timeout: 12000,
  });
  await expect(page.getByRole('complementary')).toBeHidden();
  await page.getByRole('button', { name: 'S2' }).click();
  await expect(summary).toHaveCount(0);
  expect(posts).toEqual([]);
});

test('an agent draft appears as a summary without taking over the conversation', async ({
  page,
}) => {
  let reads = 0;
  const posts: string[] = [];
  await page.route('https://fonts.googleapis.com/**', (route) => route.abort());
  await page.route('**/api/**', async (route) => {
    const path = new URL(route.request().url()).pathname;
    const respond = (data: unknown) =>
      route.fulfill({ json: { success: true, data } });
    if (route.request().method() === 'POST') posts.push(path);
    if (path.endsWith('/execution'))
      return respond({ project_id: 'project', parent_execution_id: null });
    if (path.includes('/conversation')) {
      return respond({
        session_id: 'S1',
        cursor: { epoch: 'epoch', revision: '1' },
        runs: [
          {
            session_id: 'S1',
            agent_run_id: 'run',
            turn_id: 'turn',
            created_at: '2026-12-16T00:00:00Z',
            state: { status: 'running', projection_status: 'current' },
          },
        ],
        blocks: [],
        pending_interactions: [],
        tombstones: [],
        has_more: false,
      });
    }
    if (!path.endsWith('/draft') || ++reads < 2) return respond(null);
    return respond({
      draftId: 'D1',
      revision: 1,
      goal: 'Refunds',
      nodes: [
        {
          id: 'A',
          name: 'Refund API',
          prompt: 'Implement',
          manual: false,
          executor: null,
          materials: [],
          checks: [],
        },
      ],
      edges: [
        { source: 'Start', target: 'A' },
        { source: 'A', target: 'End' },
      ],
      executors: [],
      missing: ['executor'],
    });
  });
  await page.goto('/');
  const panel = page.getByRole('complementary');
  const summary = page.getByRole('button', { name: 'Refunds' });
  await expect(summary).toBeVisible({ timeout: 25000 });
  await expectSummaryAboveInput(page);
  await expect(panel).toBeHidden();
  await summary.click();
  await expect(panel.getByRole('button', { name: /Refund API/ })).toBeVisible({
    timeout: 25000,
  });
  expect(posts).toEqual([]);
});

test('edit and confirm in the same conversation across polling, conflicts and retries', async ({
  page,
}) => {
  let draft: SessionDraft | null = null;
  const executors = [
    { executor: 'CODEX' },
    { executor: 'OPENCODE', variant: 'PLAN' },
    { executor: 'GEMINI' },
  ];
  const empty: SessionDraft = {
    draftId: 'D1',
    revision: 0,
    goal: '',
    nodes: [],
    edges: [],
    executors,
    missing: [],
    confirmationId: null,
    runId: null,
    instanceId: null,
  };
  const edits = [];
  const confirmations = [];
  let template;
  let canceled;
  let recentReads = 0;
  let refreshed = false;
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('https://fonts.googleapis.com/**', (route) => route.abort());
  await page.route('**/api/**', async (route) => {
    const path = new URL(route.request().url()).pathname;
    const body = route.request().postDataJSON();
    function respond(data: unknown) {
      return route.fulfill({ json: { success: true, data } });
    }
    if (path === '/api/sessions/S1/execution') return respond(null);
    if (path.includes('/conversation')) {
      return respond({
        session_id: path.split('/')[3],
        cursor: { epoch: 'epoch', revision: '1' },
        runs: [],
        blocks: [],
        pending_interactions: [],
        tombstones: [],
        has_more: false,
      });
    }
    if (path === '/api/sessions/recent') {
      recentReads++;
      return route.abort();
    }
    if (path.endsWith('/execution'))
      return respond({ project_id: 'project', parent_execution_id: null });
    if (path.endsWith('/context')) {
      if (draft?.runId) refreshed = true;
      return respond(null);
    }
    if (path === '/api/local/v1/workflow-runs/R1') {
      return route.fulfill({
        json: {
          id: 'R1',
          status: 'running',
          nodes: [{ node_id: 'A', status: 'running' }],
        },
      });
    }
    if (path.includes('/S2/')) return respond(null);
    switch (path.replace('/api/workflow-management/sessions/S1/draft', '')) {
      case '':
        return respond(draft);
      case '/edit':
        edits.push(body);
        if (edits.length === 1) {
          draft!.revision++;
          draft!.nodes[0].executor = executors[2];
          return route.fulfill({
            status: 409,
            json: { success: false, message: 'revision changed' },
          });
        }
        draft!.revision++;
        draft!.nodes[0].executor = executors[1];
        draft!.nodes[0].manual = true;
        draft!.nodes[0].prompt = 'Updated';
        return respond(draft);
      case '/template':
        template = body;
        return respond({ id: 'T1' });
      case '/confirm':
        confirmations.push(body);
        draft!.confirmationId = 'C1';
        if (confirmations.length === 1)
          return route.fulfill({
            status: 500,
            json: { success: false, message: 'submit failed' },
          });
        if (confirmations.length === 3) {
          draft!.runId = 'R1';
          draft!.instanceId = 'I1';
        }
        return respond(draft);
      case '/cancel':
        canceled = body;
        draft!.confirmationId = null;
        return respond(draft);
      default:
        return route.abort();
    }
  });
  draft = empty;
  await page.goto('/');
  const toggle = page.getByRole('button', { name: 'Refunds', exact: true });
  const panel = page.getByRole('complementary');
  await page.getByRole('textbox').fill('Refunds');
  draft = {
    ...empty,
    goal: 'Refunds',
    revision: 1,
    nodes: ['A', 'B'].map((id) => ({
      id,
      name: `Page ${id}`,
      executor: executors[0],
      manual: false,
      prompt: id,
      materials: ['api.yaml'],
      checks: ['Refund'],
    })),
    edges: [
      { source: 'Start', target: 'A' },
      { source: 'A', target: 'B' },
      { source: 'B', target: 'End' },
    ],
  };
  await expect(toggle).toBeVisible({ timeout: 25000 });
  expect(recentReads).toBe(0);
  await expect(panel).toBeHidden();
  await toggle.click();
  await expect(panel).toBeVisible();
  await expectSummaryAboveInput(page);
  await expect(panel.locator('.react-flow__edge')).toHaveCount(3, {
    timeout: 15000,
  });
  await expect(page.getByRole('textbox', { name: 'Chat' })).toHaveValue(
    'Refunds'
  );
  expect((await panel.boundingBox())!.x).toBeGreaterThan(400);
  await panel.getByRole('button', { name: /Page B/ }).click();
  const prompt = panel.getByLabel('Node requirements');
  await expect(prompt).toHaveValue('B');
  await panel.getByRole('button', { name: /Page A/ }).click();
  await prompt.fill('');
  await prompt.pressSequentially('Updated');
  await expect(prompt).toHaveValue('Updated');
  await panel.getByLabel('Executor').selectOption('1');
  await panel.getByLabel('Connect to End').press('Space');
  await panel.getByLabel('Connect to End').press('Escape');
  await expect(toggle).toBeFocused();
  draft.revision = 2;
  draft.nodes[0].checks.push('Partial refund');
  await expect(page.getByRole('status')).toContainText('Revision 2');
  await expect(panel).toBeHidden();
  await page.getByRole('button', { name: 'S1' }).click();
  await expect(toggle).toBeHidden();
  await page.getByRole('button', { name: 'S2' }).click();
  await toggle.click();
  await expect(panel).toContainText('Partial refund');
  await expect(prompt).toHaveValue('Updated');
  await expect(panel.getByLabel('Executor')).toHaveValue('1');
  const save = panel.getByRole('button', { name: 'Save', exact: true });
  await save.click();
  await expect(panel).toContainText('Current version: Gemini');
  await expect(save).toBeDisabled();
  await panel.getByText('Keep my change').click();
  await save.click();
  await expect(panel.getByText('Run revision 4')).toBeEnabled();
  expect(edits[0]).toMatchObject({
    draftId: 'D1',
    baseRevision: 2,
    requestId: expect.any(String),
    operations: [
      { op: 'setPrompt', nodeId: 'A', prompt: 'Updated' },
      { op: 'setExecutor', nodeId: 'A', executor: executors[1] },
      { op: 'connect', source: 'A', target: 'End' },
    ],
  });
  expect(edits[1].baseRevision).toBe(3);
  expect(edits[1].requestId).not.toBe(edits[0].requestId);
  await page.setViewportSize({ width: 320, height: 720 });
  await expect(page.getByRole('main')).toBeHidden();
  await page.getByRole('button', { name: 'Back to chat' }).click();
  await expectSummaryAboveInput(page);
  await expect(toggle).toBeFocused();
  await expect(page.getByRole('textbox', { name: 'Chat' })).toHaveValue(
    'Refunds'
  );
  await toggle.click();
  await expect(prompt).toHaveValue('Updated');
  expect(
    await panel.evaluate(
      (element) => element.scrollWidth <= element.clientWidth
    )
  ).toBe(true);
  await panel.getByText('Save as workflow').click();
  const dialog = page.getByRole('dialog');
  await dialog.getByPlaceholder('Workflow name').fill('Example');
  await dialog.getByRole('switch').click();
  await dialog.getByText('Add parameter').click();
  await dialog.getByLabel('Parameter name').fill('task');
  await dialog.getByLabel('Original text').fill('Updated');
  await dialog.getByRole('button', { name: 'Save', exact: true }).click();
  const revision = { draftId: 'D1', confirmedRevision: 4 };
  await expect
    .poll(() => template)
    .toEqual({
      ...revision,
      name: 'Example',
      callable: true,
      description: '',
      parameters: { task: 'Updated' },
    });
  await panel.getByText('Run revision 4').click();
  await expect(panel).toContainText('submit failed');
  await panel.getByText('Retry revision 4').click();
  await panel.getByText('Withdraw confirmation').click();
  await expect.poll(() => canceled).toEqual({ confirmationId: 'C1' });
  await panel.getByText('Run revision 4').click();
  await expect(panel.getByRole('button', { name: /Page A/ })).toContainText(
    'Running'
  );
  await expect(panel.getByRole('button', { name: /Page B/ })).toContainText(
    'Pending'
  );
  await expect(prompt).toBeDisabled();
  await page.getByRole('button', { name: 'Back to chat' }).click();
  await expect(page.getByRole('status')).toContainText('Running');
  await expect(page.getByRole('status')).toContainText('0/2 completed');
  await expectSummaryAboveInput(page);
  expect(confirmations).toEqual([revision, revision, revision]);
  expect(refreshed).toBe(true);
  expect(errors).toEqual([]);
});

const archivedRun = {
  runId: 'R1',
  projectId: 'P1',
  name: 'Refunds',
  status: 'succeeded',
  createdAt: '2026-12-18T01:00:00Z',
  draftId: 'D1',
  revision: 1,
};

test('a chat archives the finished run, keeps its history and discards the next draft independently', async ({
  page,
}) => {
  await page.setViewportSize({ width: 320, height: 720 });
  let archived = false;
  let discarded = false;
  let next = false;
  const posts: unknown[] = [];
  await page.route('https://fonts.googleapis.com/**', (route) => route.abort());
  await page.route('**/api/**', async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    const respond = (data: unknown) =>
      route.fulfill({ json: { success: true, data } });
    if (request.method() === 'POST') posts.push(request.postDataJSON());
    if (path.endsWith('/draft/archive')) {
      archived = true;
      return respond({ archived });
    }
    if (path.endsWith('/draft/discard')) {
      discarded = true;
      return respond({ discarded });
    }
    if (path.endsWith('/S1/draft/history'))
      return respond(archived ? [archivedRun] : []);
    if (path.endsWith('/S1/context') && !archived)
      return respond({
        main_session_id: 'S1',
        workspace_id: 'workspace',
        project_id: 'P1',
        latest_run_id: 'R1',
        instance_id: 'I1',
      });
    if (path.endsWith('/workflow-runs/R1'))
      return route.fulfill({
        json: { id: 'R1', status: 'succeeded', nodes: [] },
      });
    if (path.endsWith('/S1/draft') && !discarded && (!archived || next))
      return respond({
        draftId: next ? 'D2' : 'D1',
        revision: 1,
        goal: next ? 'Coupons' : 'Refunds',
        nodes: [
          {
            id: 'A',
            name: 'Page',
            prompt: 'Build API',
            executor: { executor: 'CODEX' },
            manual: false,
            materials: [],
            checks: [],
          },
        ],
        edges: [
          { source: 'Start', target: 'A' },
          { source: 'A', target: 'End' },
        ],
        executors: [],
        missing: [],
        runId: next ? null : 'R1',
        instanceId: next ? null : 'I1',
        confirmationId: next ? null : 'C1',
        proposal: {
          name: 'Page development',
          description: 'For UI tasks',
          parameters: { service: 'API' },
        },
      });
    return respond(null);
  });
  await page.goto('/');
  await expect(page.getByRole('status')).toContainText('Pending save');
  await expectSummaryAboveInput(page);
  const actions = page.getByRole('button', { name: 'Workflow actions' });
  await actions.click();
  await page.getByRole('button', { name: 'Save as workflow' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByPlaceholder('Workflow name')).toHaveValue(
    'Page development'
  );
  await expect(dialog.getByLabel('Original text')).toHaveValue('API');
  await expect(dialog.getByRole('switch')).not.toBeChecked();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(posts).toEqual([]);
  await actions.click();
  await page.getByRole('button', { name: /Archive and end/ }).click();
  await expect(actions).toBeHidden();
  await page.getByText('Run history (1)').click();
  await page.getByRole('button', { name: /Refunds/ }).click();
  await expect(page).toHaveURL(/#P1\/R1$/);
  next = true;
  await page.reload();
  await expect(page.getByRole('button', { name: 'Coupons' })).toBeVisible();
  await actions.click();
  await page.getByRole('button', { name: 'Discard' }).click();
  await page.getByRole('button', { name: 'Delete' }).click();
  await expect(actions).toBeHidden();
  await expect(page.getByText('Run history (1)')).toBeVisible();
  expect(posts).toEqual([
    { runId: 'R1' },
    { draftId: 'D2', confirmedRevision: 1 },
  ]);
});

test('a workflow owner can enable and revoke chat reuse without losing history', async ({
  page,
}) => {
  let callable = false;
  const changes: boolean[] = [];
  await page.route('https://fonts.googleapis.com/**', (route) => route.abort());
  await page.route('**/api/workflow-management/library/W1', async (route) => {
    if (route.request().method() === 'POST') {
      callable = route.request().postDataJSON().callable;
      changes.push(callable);
    }
    return route.fulfill({
      json: { success: true, data: { callable, history: [archivedRun] } },
    });
  });
  await page.goto('/?library');
  const toggle = page.getByRole('switch');
  await expect(toggle).toBeEnabled();
  await toggle.click();
  await expect(toggle).toBeChecked();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await page.getByText('Run history (1)').click();
  await expect(page.getByRole('button', { name: /Refunds/ })).toBeVisible();
  expect(changes).toEqual([true, false]);
});
