import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Background,
  Controls,
  MarkerType,
  ReactFlow,
  useReactFlow,
  useStore,
} from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import isEqual from 'lodash/isEqual.js';
import type { ExecutorConfig, WorkflowRunResponse } from 'shared/types';
import { Button } from '@vibe/ui/components/Button';
import { toPrettyCase } from '@/shared/lib/string';
import { buildWorkflowNodeExecutionStatusMap } from '../model/workflowCanvasVisualState';
import { hasEdge, operationKey, prerequisites } from '../model/sessionDraft';
import type { useSessionDraft } from '../model/useSessionDraft';
import { workflowNodeStatusKey } from './workflowI18n';

type Editor = ReturnType<typeof useSessionDraft>;

const fitOptions = { padding: 0.12, maxZoom: 1 };

function FitDraftOnResize() {
  const width = useStore((state) => state.width);
  const { fitView } = useReactFlow();
  useEffect(() => {
    if (width) void fitView(fitOptions);
  }, [width, fitView]);
  return null;
}
const field =
  'block mt-1 w-full min-w-0 rounded border border-secondary bg-primary p-2 text-normal';

function executorLabel(config: ExecutorConfig) {
  return [
    toPrettyCase(config.executor),
    config.variant,
    config.model_id,
    config.agent_id,
    config.reasoning_id,
    config.permission_policy,
  ]
    .filter(Boolean)
    .join(' / ');
}

export default function SessionDraftCanvas({
  editor,
  levels,
  disabled,
  run,
}: {
  editor: Editor;
  levels: string[][];
  disabled: boolean;
  run?: WorkflowRunResponse;
}) {
  const { t } = useTranslation('common');
  const { merged, latest, local, select, stage, discard } = editor;
  if (!merged || !latest) return null;
  const { draft, conflicts } = merged;
  const selected =
    draft.nodes.find((node) => node.id === local.selectedId) ?? draft.nodes[0];
  const statuses = buildWorkflowNodeExecutionStatusMap(run?.nodes);
  const nameOf = (id: string) => {
    if (id === 'Start') return t('workflow.nodes.start.label');
    if (id === 'End') return t('workflow.nodes.end.label');
    return draft.nodes.find((item) => item.id === id)?.name ?? id;
  };
  const nodes = levels.flatMap((level, row) =>
    level.map((id, column) => {
      const node = draft.nodes.find((item) => item.id === id);
      const active = id === selected?.id;
      const status = statuses[id] ?? 'pending';
      return {
        id,
        type: id === 'Start' ? 'input' : id === 'End' ? 'output' : 'default',
        position: { x: (column - (level.length - 1) / 2) * 188, y: row * 104 },
        style: {
          width: 168,
          pointerEvents: 'auto' as const,
          padding: 0,
          borderColor: active
            ? 'var(--vk-focus-ring)'
            : 'var(--vk-border-interactive)',
          background: 'var(--vk-surface-primary)',
          color: 'var(--vk-text-high)',
          borderRadius: 6,
        },
        data: {
          label: node ? (
            <button
              type="button"
              aria-pressed={active}
              onClick={() => select(id)}
              className="nodrag block w-full rounded p-2 text-sm aria-pressed:ring-2 aria-pressed:ring-[var(--vk-focus-ring)]"
            >
              <span className="block truncate font-medium" title={node.name}>
                {node.name}
              </span>
              <span className="block truncate text-xs text-low">
                {node.executor
                  ? executorLabel(node.executor)
                  : t('workflow.canvas.needsConfiguration')}
              </span>
              {draft.runId && (
                <span className="block truncate text-xs">
                  {t(`workflow.nodeStatus.${workflowNodeStatusKey(status)}`)}
                </span>
              )}
            </button>
          ) : (
            <span className="block p-2">{nameOf(id)}</span>
          ),
        },
      };
    })
  );
  const edges = draft.edges.map(({ source, target }) => ({
    source,
    target,
    id: JSON.stringify([source, target]),
    markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--vk-text-low)' },
    style: { stroke: 'var(--vk-text-low)', strokeWidth: 2 },
  }));
  const executorIndex = draft.executors.findIndex((item) =>
    isEqual(item, selected?.executor)
  );
  const waiting =
    selected &&
    draft.runId &&
    (statuses[selected.id] ?? 'pending') === 'pending'
      ? prerequisites(draft, selected.id).filter(
          (id) => id !== 'Start' && statuses[id] !== 'succeeded'
        )
      : [];
  return (
    <>
      {conflicts.map(({ operation, base, removed }) => {
        const node =
          'nodeId' in operation &&
          latest.nodes.find((item) => item.id === operation.nodeId);
        const mine =
          operation.op === 'setExecutor'
            ? executorLabel(operation.executor)
            : operation.op === 'setPrompt'
              ? operation.prompt
              : `${t(`buttons.${operation.op}`)} ${nameOf(operation.source)} → ${nameOf(operation.target)}`;
        const theirs =
          'target' in operation
            ? prerequisites(latest, operation.target).map(nameOf).join(', ')
            : node &&
              (operation.op === 'setPrompt'
                ? node.prompt
                : node.executor && executorLabel(node.executor));
        return (
          <div
            key={operationKey(operation)}
            role="alert"
            className="space-y-2 border-l-2 border-error pl-2"
          >
            <strong>
              {'nodeId' in operation &&
                base.nodes.find((item) => item.id === operation.nodeId)
                  ?.name}{' '}
              {t(
                removed ? 'workflow.draft.removed' : 'workflow.draft.conflict'
              )}
            </strong>
            <p className="whitespace-pre-wrap">
              {t('workflow.draft.mine', { value: mine })}
            </p>
            {!removed && (
              <p className="whitespace-pre-wrap">
                {t('workflow.draft.latest', {
                  value: theirs || t('workflow.canvas.needsConfiguration'),
                })}
              </p>
            )}
            <div className="flex flex-wrap gap-2">
              {!removed && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={disabled}
                  onClick={() => stage(operation, true)}
                >
                  {t('workflow.draft.keep')}
                </Button>
              )}
              <Button
                size="sm"
                variant="secondary"
                disabled={local.busy}
                onClick={() => discard(operation)}
              >
                {t('buttons.discard')}
              </Button>
            </div>
          </div>
        );
      })}
      {selected && (
        <>
          <div className="h-[300px] overflow-hidden rounded border border-secondary bg-primary">
            <ReactFlow
              key={JSON.stringify(levels)}
              nodes={nodes}
              edges={edges}
              nodesDraggable={false}
              nodesConnectable={!disabled}
              nodesFocusable={false}
              edgesFocusable={false}
              elementsSelectable={false}
              deleteKeyCode={null}
              fitView
              fitViewOptions={fitOptions}
              minZoom={0.2}
              zoomOnScroll={false}
              preventScrolling={false}
              onConnect={({ source, target }) => {
                if (
                  source !== target &&
                  !(source === 'Start' && target === 'End') &&
                  !hasEdge(draft.edges, { source, target })
                )
                  stage({ op: 'connect', source, target });
              }}
            >
              <FitDraftOnResize />
              <Background />
              <Controls showInteractive={false} orientation="horizontal" />
            </ReactFlow>
          </div>
          <label className="block font-medium">
            {t('workflow.canvas.nodeFallback')}
            <select
              className={field}
              value={selected.id}
              onChange={(event) => select(event.target.value)}
            >
              {draft.nodes.map((node) => (
                <option key={node.id} value={node.id}>
                  {node.name}
                </option>
              ))}
            </select>
          </label>
          <fieldset className="min-w-0 space-y-3" disabled={disabled}>
            <label className="block">
              {t('workflow.agentEdit.executor')}{' '}
              {selected.manual && t('workflow.draft.manual')}
              <select
                className={field}
                value={executorIndex}
                onChange={(event) => {
                  const executor = draft.executors[Number(event.target.value)];
                  if (executor)
                    stage({ op: 'setExecutor', nodeId: selected.id, executor });
                }}
              >
                {executorIndex < 0 && (
                  <option value={-1} disabled>
                    {selected.executor
                      ? executorLabel(selected.executor)
                      : t('workflow.agentEdit.selectExecutor')}
                  </option>
                )}
                {draft.executors.map((item, index) => (
                  <option key={index} value={index}>
                    {executorLabel(item)}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              {t('workflow.draft.prompt')}
              <textarea
                className={field}
                rows={4}
                value={selected.prompt}
                onChange={(event) =>
                  stage({
                    op: 'setPrompt',
                    nodeId: selected.id,
                    prompt: event.target.value,
                  })
                }
              />
            </label>
            <fieldset className="min-w-0">
              <legend>{t('workflow.draft.dependencies')}</legend>
              <div className="flex flex-wrap gap-2">
                {['Start', ...draft.nodes.map((node) => node.id), 'End']
                  .filter((id) => id !== selected.id)
                  .map((id) => {
                    const edge =
                      id === 'End'
                        ? { source: selected.id, target: id }
                        : { source: id, target: selected.id };
                    const checked = hasEdge(draft.edges, edge);
                    return (
                      <label
                        key={id}
                        className="flex min-h-8 min-w-0 items-center gap-1"
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() =>
                            stage({
                              ...edge,
                              op: checked ? 'disconnect' : 'connect',
                            })
                          }
                        />
                        {id === 'End' ? t('workflow.draft.toEnd') : nameOf(id)}
                      </label>
                    );
                  })}
              </div>
            </fieldset>
          </fieldset>
          {waiting.length > 0 && (
            <p>
              {t('workflow.draft.waiting', {
                nodes: waiting.map(nameOf).join(', '),
              })}
            </p>
          )}
          <dl className="space-y-1">
            {(['materials', 'checks'] as const).map((key) => (
              <div key={key}>
                <dt className="font-medium">{t(`workflow.draft.${key}`)}</dt>
                <dd className="whitespace-pre-wrap text-low">
                  {selected[key].join('\n') || '–'}
                </dd>
              </div>
            ))}
          </dl>
        </>
      )}
    </>
  );
}
