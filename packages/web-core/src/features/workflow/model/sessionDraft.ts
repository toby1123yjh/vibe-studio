import isEqual from 'lodash/isEqual.js';
import type { ExecutorConfig } from 'shared/types';

export interface DraftNode {
  id: string;
  name: string;
  prompt: string;
  executor: ExecutorConfig | null;
  manual: boolean;
  materials: string[];
  checks: string[];
}

export interface DraftEdge {
  source: string;
  target: string;
}

export interface WorkflowProposal {
  name: string;
  description: string;
  parameters: Record<string, string>;
}

export interface SessionDraft {
  draftId: string;
  revision: number;
  goal: string;
  nodes: DraftNode[];
  edges: DraftEdge[];
  executors: ExecutorConfig[];
  missing: string[];
  confirmationId: string | null;
  runId: string | null;
  instanceId: string | null;
  sourceWorkflowId?: string | null;
  sourceRevision?: number | null;
  proposal?: WorkflowProposal | null;
}

export type DraftOperation =
  | { op: 'setExecutor'; nodeId: string; executor: ExecutorConfig }
  | { op: 'setPrompt'; nodeId: string; prompt: string }
  | ({ op: 'connect' | 'disconnect' } & DraftEdge);

export interface DraftEdit {
  base: SessionDraft;
  operation: DraftOperation;
}

export function operationKey(operation: DraftOperation) {
  return JSON.stringify(
    'nodeId' in operation
      ? [operation.op, operation.nodeId]
      : ['edge', operation.source, operation.target]
  );
}

export function hasEdge(edges: DraftEdge[], edge: DraftEdge) {
  return edges.some(
    ({ source, target }) => source === edge.source && target === edge.target
  );
}

export function prerequisites(draft: SessionDraft, id: string) {
  return draft.edges
    .filter(({ target }) => target === id)
    .map(({ source }) => source)
    .sort();
}

function editStatus({ base, operation }: DraftEdit, latest: SessionDraft) {
  if (base.draftId !== latest.draftId) return 'removed';
  if ('nodeId' in operation) {
    const before = base.nodes.find((node) => node.id === operation.nodeId);
    const current = latest.nodes.find((node) => node.id === operation.nodeId);
    if (!before || !current) return 'removed';
    if (operation.op === 'setPrompt') {
      if (current.prompt === operation.prompt) return 'saved';
      return before.prompt === current.prompt ? 'pending' : 'conflict';
    }
    if (current.manual && isEqual(current.executor, operation.executor))
      return 'saved';
    if (!latest.executors.some((item) => isEqual(item, operation.executor)))
      return 'removed';
    return isEqual(before.executor, current.executor) &&
      before.manual === current.manual
      ? 'pending'
      : 'conflict';
  }
  const { source, target } = operation;
  if (
    (source !== 'Start' && !latest.nodes.some((node) => node.id === source)) ||
    (target !== 'End' && !latest.nodes.some((node) => node.id === target))
  )
    return 'removed';
  if (hasEdge(latest.edges, operation) === (operation.op === 'connect'))
    return 'saved';
  return isEqual(prerequisites(base, target), prerequisites(latest, target))
    ? 'pending'
    : 'conflict';
}

export function stageEdit(
  edits: DraftEdit[],
  base: SessionDraft,
  operation: DraftOperation,
  resolveConflict = false
) {
  const key = operationKey(operation);
  const previous = edits.find((edit) => operationKey(edit.operation) === key);
  const remaining = edits.filter((edit) => edit !== previous);
  const next = {
    base: previous && !resolveConflict ? previous.base : base,
    operation,
  };
  return editStatus(next, base) === 'saved' ? remaining : [...remaining, next];
}

export function mergeDraft(latest: SessionDraft, edits: DraftEdit[]) {
  const pending: DraftEdit[] = [];
  const conflicts: (DraftEdit & { removed: boolean })[] = [];
  const nodes = latest.nodes.map((node) => ({ ...node }));
  let edges = latest.edges;
  for (const edit of edits) {
    const status = editStatus(edit, latest);
    if (status === 'saved') continue;
    pending.push(edit);
    if (latest.runId || latest.confirmationId) {
      conflicts.push({ ...edit, removed: false });
      continue;
    }
    if (status !== 'pending') {
      conflicts.push({ ...edit, removed: status === 'removed' });
      if (status === 'removed') continue;
    }
    const { operation } = edit;
    if ('nodeId' in operation) {
      const node = nodes.find((item) => item.id === operation.nodeId)!;
      if (operation.op === 'setPrompt') node.prompt = operation.prompt;
      else {
        node.executor = operation.executor;
        node.manual = true;
      }
    } else if (operation.op === 'connect') {
      edges = [
        ...edges,
        { source: operation.source, target: operation.target },
      ];
    } else {
      edges = edges.filter(
        (edge) =>
          edge.source !== operation.source || edge.target !== operation.target
      );
    }
  }
  return { draft: { ...latest, nodes, edges }, pending, conflicts };
}

export function draftLayout({ nodes, edges }: SessionDraft) {
  const ids = ['Start', ...nodes.map((node) => node.id), 'End'];
  const remaining = new Set(ids);
  const levels: string[][] = [];
  let valid = ids.every(
    (id) =>
      (id === 'Start') === !edges.some((edge) => edge.target === id) &&
      (id === 'End') === !edges.some((edge) => edge.source === id)
  );
  while (remaining.size) {
    const level = [...remaining].filter(
      (id) =>
        !edges.some((edge) => edge.target === id && remaining.has(edge.source))
    );
    if (!level.length) {
      valid = false;
      levels.push([...remaining]);
      break;
    }
    levels.push(level);
    level.forEach((id) => remaining.delete(id));
  }
  return { levels, valid };
}
