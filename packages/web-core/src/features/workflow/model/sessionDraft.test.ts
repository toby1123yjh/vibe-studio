import { expect, test } from '@playwright/test';
import {
  draftLayout,
  mergeDraft,
  stageEdit,
  type SessionDraft,
} from './sessionDraft';

const draft: SessionDraft = {
  draftId: 'draft',
  revision: 1,
  goal: 'Refunds',
  nodes: ['A', 'B'].map((id) => ({
    id,
    name: id,
    executor: null,
    manual: false,
    prompt: id,
    materials: [],
    checks: [],
  })),
  edges: [
    { source: 'Start', target: 'A' },
    { source: 'A', target: 'B' },
    { source: 'B', target: 'End' },
  ],
  executors: [{ executor: 'CODEX' }, { executor: 'OPENCODE' }],
  missing: [],
  confirmationId: null,
  runId: null,
  instanceId: null,
};
const choice = {
  op: 'setExecutor',
  nodeId: 'B',
  executor: draft.executors[1],
} as const;
const edits = stageEdit([], draft, choice);

test('rebases the manual choice onto the new graph and preserves checks', () => {
  const updated = structuredClone(draft);
  updated.revision = 4;
  updated.nodes[1].checks.push('Partial refund');
  updated.edges.push({ source: 'Start', target: 'B' });
  const merged = mergeDraft(updated, edits);
  expect(merged.conflicts).toEqual([]);
  expect(merged.draft.nodes[1]).toMatchObject({
    executor: choice.executor,
    manual: true,
    checks: ['Partial refund'],
  });
  expect(merged.draft.edges).toEqual(updated.edges);
  expect(mergeDraft(merged.draft, edits).pending).toEqual([]);
});

test('requires an explicit choice on conflict and keeps orphaned edits', () => {
  const updated = structuredClone(draft);
  updated.nodes[1].executor = draft.executors[0];
  expect(mergeDraft(updated, edits).conflicts[0].removed).toBe(false);
  expect(
    mergeDraft(updated, stageEdit(edits, updated, choice, true)).conflicts
  ).toEqual([]);
  updated.nodes.pop();
  expect(mergeDraft(updated, edits).conflicts[0]).toMatchObject({
    removed: true,
    operation: choice,
  });
  expect(
    mergeDraft({ ...draft, draftId: 'another' }, edits).conflicts[0].removed
  ).toBe(true);
});

test('typing after a concurrent prompt update does not acknowledge the conflict', () => {
  const operation = { op: 'setPrompt', nodeId: 'B', prompt: 'Local' } as const;
  const pending = stageEdit([], draft, operation);
  const updated = structuredClone(draft);
  updated.nodes[1].prompt = 'Remote';
  const continued = stageEdit(pending, updated, {
    ...operation,
    prompt: 'Local edit',
  });
  expect(mergeDraft(updated, continued).conflicts).toHaveLength(1);
  updated.runId = 'accepted';
  const locked = mergeDraft(updated, continued);
  expect(locked.draft.nodes[1].prompt).toBe('Remote');
  expect(locked.pending[0].operation).toMatchObject({ prompt: 'Local edit' });
});

test('stages dependency changes atomically and blocks cycles, disconnected paths and concurrent rewires', () => {
  const remove = stageEdit([], draft, {
    op: 'disconnect',
    source: 'A',
    target: 'B',
  });
  expect(draftLayout(mergeDraft(draft, remove).draft).valid).toBe(false);
  const parallel = stageEdit(
    stageEdit(remove, draft, { op: 'connect', source: 'Start', target: 'B' }),
    draft,
    { op: 'connect', source: 'A', target: 'End' }
  );
  expect(draftLayout(mergeDraft(draft, parallel).draft)).toEqual({
    levels: [['Start'], ['A', 'B'], ['End']],
    valid: true,
  });
  const changed = {
    ...draft,
    edges: [...draft.edges, { source: 'Start', target: 'B' }],
  };
  expect(mergeDraft(changed, remove).conflicts).toHaveLength(1);
  const cyclic = stageEdit([], draft, {
    op: 'connect',
    source: 'B',
    target: 'A',
  });
  expect(draftLayout(mergeDraft(draft, cyclic).draft).valid).toBe(false);
});
