import { lazy, Suspense, useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  ArrowLeft,
  ArrowUpRight,
  ChevronDown,
  ChevronUp,
  MoreHorizontal,
  Archive,
  Save,
  Square,
  Trash2,
  Play,
  Workflow,
} from 'lucide-react';
import { Button } from '@vibe/ui/components/Button';
import { useAppNavigation } from '@/shared/hooks/useAppNavigation';
import { useAppShellProjects } from '@/shared/hooks/useAppShellProjects';
import {
  useWorkflowRun,
  useWorkflowRunMutations,
} from '@/shared/hooks/useWorkflowRun';
import { getWorkflowRunActionGate } from '../model/workflowRuntimeView';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@vibe/ui/components/Popover';
import { RunHistory, SaveWorkflowDialog } from './WorkflowLibrary';
import type { HistoryItem, SavedWorkflow } from '@/shared/lib/sessionDraftApi';
import { useHostId } from '@/shared/providers/HostIdProvider';
import { draftLayout } from '../model/sessionDraft';
import { buildWorkflowNodeExecutionStatusMap } from '../model/workflowCanvasVisualState';
import { useSessionDraft } from '../model/useSessionDraft';
import { workflowNodeStatusKey } from './workflowI18n';
import './session-workflow.css';

const SessionDraftCanvas = lazy(() => import('./SessionDraftCanvas'));

interface Props {
  sessionId: string;
  workspaceId: string;
  summaryHost: HTMLDivElement | null;
}

export function SessionWorkflow(props: Props) {
  const shell = useAppShellProjects();
  const hostId = useHostId();
  if (shell?.deployment !== 'local' || hostId) return null;
  return <WorkflowPanel {...props} />;
}

function WorkflowPanel({ sessionId, workspaceId, summaryHost }: Props) {
  const { t } = useTranslation('common');
  const navigation = useAppNavigation();
  const editor = useSessionDraft(sessionId, workspaceId);
  const { expanded, merged, local, readError, context } = editor;
  const draft = merged?.draft;
  const bound =
    context?.main_session_id === sessionId &&
    context.workspace_id === workspaceId
      ? context
      : null;
  const runId = bound?.latest_run_id ?? draft?.runId;
  const run = useWorkflowRun(runId, {
    refetchIntervalMs: expanded ? 2000 : 5000,
  });
  const panelId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [saving, setSaving] = useState<SavedWorkflow | null>(null);
  const [menu, setMenu] = useState(false);
  const [stopError, setStopError] = useState('');
  const [discarding, setDiscarding] = useState(false);
  const { cancelRun, isCanceling } = useWorkflowRunMutations();
  const showHistory = editor.history.length > 0;
  const dialog = saving && (
    <SaveWorkflowDialog
      initial={saving}
      onClose={() => setSaving(null)}
      onSave={editor.saveTemplate}
    />
  );
  function saveHistory(item: HistoryItem) {
    if (item.draftId && item.revision !== null) {
      setMenu(false);
      setSaving({
        draftId: item.draftId,
        confirmedRevision: item.revision,
        name: item.name,
        description: '',
        parameters: {},
        callable: false,
      });
    }
  }
  const hasGraph =
    !!draft?.nodes.length &&
    (!runId ||
      draft.runId === runId ||
      (!!draft.instanceId && draft.instanceId === bound?.instance_id));
  const dirty = !!merged?.pending.length;
  const history = showHistory && (
    <RunHistory items={editor.history} onSave={saveHistory} />
  );
  if (!hasGraph && !runId && !dirty) {
    return (
      <>
        {dialog}
        {summaryHost &&
          history &&
          createPortal(
            <div className="max-h-48 overflow-auto px-2">{history}</div>,
            summaryHost
          )}
      </>
    );
  }

  const locked = !!(runId || draft?.confirmationId);
  const layout = draft && draftLayout(draft);
  const blocked = !!(local.busy || readError || merged?.conflicts.length);
  const otherWorkflow =
    context &&
    !locked &&
    (!draft?.instanceId || context.instance_id !== draft.instanceId);
  const ready =
    hasGraph &&
    !dirty &&
    !blocked &&
    layout?.valid &&
    !draft.missing.length &&
    !!draft.goal.trim() &&
    draft.nodes.every((node) => node.executor && node.prompt.trim());
  const title = t('workflow.draft.canvas');
  const saveButton = hasGraph && (
    <Button
      variant="ghost"
      size="sm"
      disabled={!ready}
      onClick={() => {
        setMenu(false);
        setSaving({
          draftId: draft.draftId,
          confirmedRevision: draft.revision,
          name: draft.goal.slice(0, 100),
          description: '',
          parameters: {},
          callable: false,
          ...draft.proposal,
        });
      }}
    >
      <Save size={15} aria-hidden />
      {t('workflow.library.save')}
    </Button>
  );
  const canStop = run.data && getWorkflowRunActionGate(run.data).canCancel;
  const canArchive =
    hasGraph &&
    run.data &&
    !canStop &&
    ['succeeded', 'failed', 'canceled'].includes(run.data.status);
  const goal = (hasGraph && draft.goal.trim()) || bound?.workflow_name || title;
  const statuses = buildWorkflowNodeExecutionStatusMap(run.data?.nodes);
  const progress =
    hasGraph && run.data
      ? t('workflow.draft.progress', {
          completed: draft.nodes.filter(
            (node) => statuses[node.id] === 'succeeded'
          ).length,
          total: draft.nodes.length,
        })
      : null;
  const revision =
    hasGraph && t('workflow.draft.revision', { revision: draft.revision });
  const status = run.error
    ? t('workflow.draft.unavailable')
    : runId
      ? run.data
        ? t(`workflow.runStatus.${workflowNodeStatusKey(run.data.status)}`)
        : t('workflow.draft.accepted')
      : draft?.confirmationId
        ? t('workflow.draft.confirmed')
        : dirty
          ? t('workflow.editor.unsavedChangesTitle')
          : ready
            ? t('workflow.draft.ready')
            : t('workflow.draft.pending');
  const confirm = hasGraph && !runId && !otherWorkflow && (
    <Button size="sm" disabled={!ready} onClick={editor.confirm}>
      <Play size={14} aria-hidden />
      {editor.retryConfirm || draft.confirmationId
        ? t('workflow.draft.retry', { revision: draft.revision })
        : t('workflow.draft.confirm', { revision: draft.revision })}
    </Button>
  );
  function closeCanvas() {
    editor.toggle(false);
    requestAnimationFrame(() =>
      trigger.current?.focus({ preventScroll: true })
    );
  }
  const summary = (
    <div className="session-workflow-toolbar flex min-w-0 items-center gap-x-2 rounded-[var(--vk-radius-md)] border border-secondary bg-secondary px-2 text-sm">
      {hasGraph || dirty ? (
        <Button
          ref={trigger}
          variant={expanded ? 'secondary' : 'ghost'}
          size="sm"
          className="min-w-0 justify-start px-1"
          title={goal}
          aria-expanded={expanded}
          aria-controls={expanded ? panelId : undefined}
          onClick={() => editor.toggle(!expanded)}
        >
          <Workflow size={16} className="shrink-0 text-brand" aria-hidden />
          <span className="truncate">{goal}</span>
          {expanded ? (
            <ChevronDown size={14} className="shrink-0" aria-hidden />
          ) : (
            <ChevronUp size={14} className="shrink-0" aria-hidden />
          )}
        </Button>
      ) : (
        <span
          className="inline-flex min-w-0 items-center gap-2 font-medium"
          title={goal}
        >
          <Workflow size={16} className="shrink-0" aria-hidden />
          <span className="truncate">{goal}</span>
        </span>
      )}
      <span
        className="session-workflow-status min-w-0 text-low tabular-nums"
        role="status"
      >
        {[
          status,
          draft?.proposal && t('workflow.library.proposed'),
          progress,
          !runId && revision,
          !runId &&
            hasGraph &&
            t('workflow.draft.nodes', { count: draft.nodes.length }),
        ]
          .filter(Boolean)
          .join(' · ')}
      </span>
      {(run.error || (readError && !expanded && hasGraph)) && (
        <Button
          size="sm"
          variant="link"
          onClick={() =>
            run.error ? void run.refetch() : void editor.refresh()
          }
        >
          {t('buttons.retry')}
        </Button>
      )}
      {runId && bound?.project_id && (
        <Button
          className="ml-auto shrink-0 px-1"
          variant="link"
          size="sm"
          onClick={() =>
            navigation.goToProjectWorkflowRun(bound.project_id, runId)
          }
        >
          {t('workflow.draft.details')}
          <ArrowUpRight size={14} aria-hidden />
        </Button>
      )}
      {(hasGraph || showHistory || canStop) && (
        <Popover
          open={menu}
          onOpenChange={(open) => {
            setMenu(open);
            setDiscarding(false);
          }}
        >
          <PopoverTrigger asChild>
            <Button
              size="icon"
              variant="icon"
              className={runId && bound?.project_id ? '' : 'ml-auto'}
              aria-label={t('workflow.library.more')}
              title={t('workflow.library.more')}
            >
              <MoreHorizontal size={17} aria-hidden />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            side="top"
            className="flex max-h-[65dvh] w-64 max-w-[90vw] flex-col items-stretch overflow-auto p-2 [&_button]:justify-start"
          >
            {saveButton}
            {hasGraph && !locked && (
              <Button
                variant={discarding ? 'destructive' : 'ghost'}
                size="sm"
                disabled={local.busy}
                onClick={() => {
                  if (!discarding) {
                    setDiscarding(true);
                    return;
                  }
                  setDiscarding(false);
                  setMenu(false);
                  editor.discardDraft();
                }}
              >
                <Trash2 size={15} aria-hidden />
                {discarding ? t('buttons.delete') : t('buttons.discard')}
              </Button>
            )}
            {canStop && runId && (
              <Button
                variant="ghost"
                size="sm"
                disabled={isCanceling}
                onClick={async () => {
                  setStopError('');
                  try {
                    await cancelRun(runId);
                    setMenu(false);
                  } catch (error) {
                    setStopError(String(error));
                  }
                }}
              >
                <Square size={14} aria-hidden />
                {t('workflow.library.stop')}
              </Button>
            )}
            {canArchive && runId && (
              <Button
                variant="ghost"
                size="sm"
                disabled={local.busy}
                onClick={() => {
                  editor.archive(runId);
                  setMenu(false);
                }}
              >
                <Archive size={15} aria-hidden />
                {t('workflow.library.archive')}
              </Button>
            )}
            {stopError && (
              <p role="alert" className="text-sm text-error">
                {stopError}
              </p>
            )}
            {history}
          </PopoverContent>
        </Popover>
      )}
      {!expanded && local.error && (
        <span
          role="alert"
          className="min-w-0 truncate text-error"
          title={local.error}
        >
          {local.error}
        </span>
      )}
    </div>
  );
  return (
    <>
      {dialog}
      {summaryHost && createPortal(summary, summaryHost)}
      {expanded && (hasGraph || dirty) && (
        <aside
          id={panelId}
          aria-label={title}
          aria-busy={local.busy}
          className="session-workflow-panel flex min-h-0 min-w-0 flex-col bg-secondary text-sm text-normal"
          onKeyDown={(event) => {
            if (
              event.key !== 'Escape' ||
              event.defaultPrevented ||
              event.nativeEvent.isComposing
            )
              return;
            event.preventDefault();
            event.stopPropagation();
            closeCanvas();
          }}
        >
          <div className="session-workflow-back shrink-0 border-b border-secondary bg-primary p-1">
            <Button variant="ghost" size="sm" onClick={closeCanvas}>
              <ArrowLeft size={16} aria-hidden />
              {t('workflow.draft.back')}
            </Button>
          </div>
          <div className="min-h-0 flex-1 space-y-3 overflow-y-auto overscroll-contain p-3">
            {draft?.goal && (
              <h3 className="whitespace-pre-wrap font-medium text-high">
                {draft.goal}
              </h3>
            )}
            {local.error && (
              <p role="alert" className="text-error">
                {local.error}
              </p>
            )}
            {readError && (
              <div role="alert">
                {readError.message}{' '}
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void editor.refresh()}
                >
                  {t('buttons.retry')}
                </Button>
              </div>
            )}
            {otherWorkflow && <p role="alert">{t('workflow.draft.bound')}</p>}
            {hasGraph &&
              draft.missing.map((item) => (
                <p key={item} className="text-error">
                  {item}
                </p>
              ))}
            {run.data?.error_text && <p role="alert">{run.data.error_text}</p>}
            {draft && layout && (hasGraph || dirty) && (
              <Suspense fallback={<p>{t('workflow.runPage.canvas')}</p>}>
                <SessionDraftCanvas
                  editor={editor}
                  levels={layout.levels}
                  disabled={locked || !!local.busy}
                  run={run.data}
                />
              </Suspense>
            )}
            {hasGraph && !layout?.valid && (
              <p role="alert" className="text-error">
                {t('workflow.draft.invalid')}
              </p>
            )}
            {saveButton}
            {local.savedTemplate && (
              <p role="status">
                {t('workflow.editor.templateSavedMessage', {
                  name: local.savedTemplate,
                })}
              </p>
            )}
          </div>
          {((hasGraph && !runId) || dirty) && (
            <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-secondary bg-primary p-2">
              {dirty && (
                <>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={local.busy}
                    onClick={() => editor.discard()}
                  >
                    {t('buttons.discard')}
                  </Button>
                  {!locked && (
                    <Button
                      size="sm"
                      disabled={blocked || !layout?.valid}
                      onClick={editor.save}
                    >
                      {t('buttons.save')}
                    </Button>
                  )}
                </>
              )}
              {draft?.confirmationId && !runId && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={local.busy}
                  onClick={editor.cancel}
                >
                  {t('workflow.draft.cancel')}
                </Button>
              )}
              {!dirty && confirm}
            </div>
          )}
        </aside>
      )}
    </>
  );
}
