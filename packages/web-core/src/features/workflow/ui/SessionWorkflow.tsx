import { lazy, Suspense, useId, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp, Play, Workflow } from 'lucide-react';
import { Button } from '@vibe/ui/components/Button';
import type { SessionCursor } from 'shared/types';
import { useAppNavigation } from '@/shared/hooks/useAppNavigation';
import { useAppShellProjects } from '@/shared/hooks/useAppShellProjects';
import {
  findAppShellRecentSession,
  useAppShellRecentSessions,
} from '@/shared/hooks/useAppShellRecentSessions';
import { useWorkflowRun } from '@/shared/hooks/useWorkflowRun';
import { useHostId } from '@/shared/providers/HostIdProvider';
import { sessionsApi } from '@/shared/lib/api';
import { executionDataApi } from '@/shared/lib/executionDataApi';
import { draftLayout } from '../model/sessionDraft';
import { useSessionDraft } from '../model/useSessionDraft';
import { workflowNodeStatusKey } from './workflowI18n';
import './session-workflow.css';

const SessionDraftCanvas = lazy(() => import('./SessionDraftCanvas'));

interface Props {
  sessionId: string;
  workspaceId: string;
}

export function SessionWorkflow({ sessionId, workspaceId }: Props) {
  const shell = useAppShellProjects();
  const hostId = useHostId();
  const session = findAppShellRecentSession(
    useAppShellRecentSessions(),
    sessionId
  );
  const local = shell?.deployment === 'local' && !hostId;
  const membership = useQuery({
    queryKey: [
      'session-workflow-project',
      shell?.scopeKey,
      workspaceId,
      sessionId,
    ],
    queryFn: async ({ signal }) => {
      const execution = await sessionsApi.getExecution(sessionId, hostId);
      if (execution)
        return execution.parent_execution_id ? null : execution.project_id;
      let cursor: SessionCursor | null = null;
      do {
        const page = await executionDataApi.listRecentSessions({
          hostId,
          signal,
          cursor,
          limit: 100,
        });
        const match = findAppShellRecentSession(page.sessions, sessionId);
        if (match?.workspace_id === workspaceId) return match.project_id;
        if (cursor && page.next_cursor?.id === cursor.id) break;
        cursor = page.next_cursor;
      } while (cursor);
      return null;
    },
    enabled: local && !session,
    retry: false,
  });
  if (!local || (session && session.workspace_id !== workspaceId)) return null;
  const projectId = session ? session.project_id : membership.data;
  if (!projectId) return null;
  return (
    <WorkflowPanel
      sessionId={sessionId}
      workspaceId={workspaceId}
      projectId={projectId}
    />
  );
}

function WorkflowPanel({
  sessionId,
  workspaceId,
  projectId,
}: Props & { projectId: string }) {
  const { t } = useTranslation('common');
  const navigation = useAppNavigation();
  const editor = useSessionDraft(sessionId, workspaceId);
  const { expanded, merged, local, readError, context } = editor;
  const draft = merged?.draft;
  const runId = draft?.runId;
  const run = useWorkflowRun(runId, {
    enabled: expanded,
    refetchIntervalMs: 2000,
  });
  const panelId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [name, setName] = useState('');
  if (context && !draft && !expanded) return null;

  const locked = !!(runId || draft?.confirmationId);
  const dirty = !!merged?.pending.length;
  const layout = draft && draftLayout(draft);
  const blocked = !!(local.busy || readError || merged?.conflicts.length);
  const hasGraph = !!draft?.nodes.length;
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
  const title = t('workflow.draft.title');
  const revision =
    draft && t('workflow.draft.revision', { revision: draft.revision });
  const status = runId
    ? run.data
      ? t(`workflow.runStatus.${workflowNodeStatusKey(run.data.status)}`)
      : t('workflow.draft.accepted')
    : draft?.confirmationId
      ? t('workflow.draft.confirmed')
      : dirty
        ? t('workflow.editor.unsavedChangesTitle')
        : null;
  const confirm = hasGraph && !runId && !otherWorkflow && (
    <Button size="sm" disabled={!ready} onClick={editor.confirm}>
      <Play size={14} aria-hidden />
      {editor.retryConfirm || draft.confirmationId
        ? t('workflow.draft.retry', { revision: draft.revision })
        : t('workflow.draft.confirm', { revision: draft.revision })}
    </Button>
  );
  return (
    <>
      <div className="session-workflow-toolbar flex min-w-0 flex-wrap items-center gap-2 border-b border-secondary bg-primary px-2 py-1 text-sm">
        <Button
          ref={trigger}
          variant="ghost"
          size="sm"
          aria-expanded={expanded}
          aria-controls={expanded ? panelId : undefined}
          onClick={() => editor.toggle(!expanded)}
        >
          <Workflow size={16} aria-hidden />
          {title}
          {expanded ? (
            <ChevronUp size={14} aria-hidden />
          ) : (
            <ChevronDown size={14} aria-hidden />
          )}
        </Button>
        <span className="min-w-0 text-low" role="status">
          {[revision, status].filter(Boolean).join(' · ')}
        </span>
        {!expanded && ready && <div className="ml-auto">{confirm}</div>}
      </div>
      {expanded && (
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
            editor.toggle(false);
            trigger.current?.focus();
          }}
        >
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
            {!hasGraph && !readError && !local.error && (
              <p role="status">{t('workflow.draft.empty')}</p>
            )}
            {otherWorkflow && <p role="alert">{t('workflow.draft.bound')}</p>}
            {hasGraph &&
              draft.missing.map((item) => (
                <p key={item} className="text-error">
                  {item}
                </p>
              ))}
            {runId && (
              <div className="flex flex-wrap items-center gap-2">
                <span>{t('workflow.draft.accepted')}</span>
                <Button
                  variant="link"
                  size="sm"
                  onClick={() =>
                    navigation.goToProjectWorkflowRun(projectId, runId)
                  }
                >
                  {t('workflow.runPage.workflowRun', { id: runId.slice(0, 8) })}
                </Button>
                {run.error && (
                  <Button size="sm" onClick={() => void run.refetch()}>
                    {t('buttons.retry')}
                  </Button>
                )}
                {run.data?.error_text && (
                  <p role="alert">{run.data.error_text}</p>
                )}
              </div>
            )}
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
            {hasGraph && (
              <details>
                <summary className="cursor-pointer">
                  {t('workflow.editor.saveAsTemplate')}
                </summary>
                <form
                  className="mt-2 flex flex-wrap gap-2"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (ready) editor.saveTemplate(name);
                  }}
                >
                  <input
                    className="min-w-0 flex-1 rounded border border-secondary bg-primary px-2"
                    aria-label={t('workflow.editor.workflowNamePlaceholder')}
                    placeholder={t('workflow.editor.workflowNamePlaceholder')}
                    value={name}
                    onChange={(event) => setName(event.target.value)}
                  />
                  <Button size="sm" disabled={!ready || !name.trim()}>
                    {t('buttons.save')}
                  </Button>
                </form>
                {local.savedTemplate && (
                  <p role="status">
                    {t('workflow.editor.templateSavedMessage', {
                      name: local.savedTemplate,
                    })}
                  </p>
                )}
              </details>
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
