import { expect, test } from '@playwright/test';
import type { SessionDraft } from '../../src/features/workflow/model/sessionDraft';

test('an agent can open the canvas from an ordinary conversation without a click', async ({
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
  let opened;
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
      const cursor = new URL(route.request().url()).searchParams.get(
        'cursor_id'
      );
      return respond(
        cursor === 'older'
          ? {
              sessions: [
                { id: 'S1', workspace_id: 'workspace', project_id: 'project' },
              ],
              next_cursor: null,
            }
          : {
              sessions: [],
              next_cursor: { id: 'older', updated_at: '2026-12-16T00:00:00Z' },
            }
      );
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
      case '/open':
        opened = body;
        draft = empty;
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
  await page.goto('/');
  const toggle = page.getByRole('button', { name: 'Plan workflow' });
  const panel = page.getByRole('complementary');
  await expect(toggle).toBeVisible({ timeout: 25000 });
  await page.getByLabel('Chat').fill('Refunds');
  await toggle.click();
  await expect(panel).toContainText('Send your request');
  await expect.poll(() => opened).toEqual({});
  await toggle.click();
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
  await expect(panel).toBeVisible();
  await expect(panel.locator('.react-flow__edge')).toHaveCount(3, {
    timeout: 15000,
  });
  await expect(page.getByLabel('Chat')).toHaveValue('Refunds');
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
  await expect(page.getByRole('status')).toBeEmpty();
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
  expect((await panel.boundingBox())!.y).toBeGreaterThan(300);
  expect(
    await panel.evaluate(
      (element) => element.scrollWidth <= element.clientWidth
    )
  ).toBe(true);
  await panel.getByText('Save as template').click();
  await panel.getByPlaceholder('Workflow name').fill('Example');
  await save.click();
  const revision = { draftId: 'D1', confirmedRevision: 4 };
  await expect.poll(() => template).toEqual({ ...revision, name: 'Example' });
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
  expect(confirmations).toEqual([revision, revision, revision]);
  expect(refreshed).toBe(true);
  expect(errors).toEqual([]);
});
