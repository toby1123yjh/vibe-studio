import { useEffect, useMemo } from 'react';
import { createStore, useStore } from 'zustand';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { useAgentRunSession } from '@/features/agent-runtime/model/AgentRunSessionContext';
import { sessionExecutorConfigKey } from '@/shared/hooks/sessionExecutorConfigKeys';
import { workspaceSessionKeys } from '@/shared/hooks/workspaceSessionKeys';
import { useWorkflowMainSessionContext } from '@/shared/hooks/useWorkflowManagement';
import { workflowTemplateQueryKeys } from '@/shared/hooks/useWorkflowTemplates';
import { ApiError } from '@/shared/lib/api';
import { invalidateSessionDiscovery } from '@/shared/lib/sessionDiscoveryCache';
import { sessionDraftApi } from '@/shared/lib/sessionDraftApi';
import { useHostId } from '@/shared/providers/HostIdProvider';
import {
  mergeDraft,
  operationKey,
  stageEdit,
  type DraftEdit,
  type DraftOperation,
  type SessionDraft,
} from './sessionDraft';

interface LocalDraft {
  edits: DraftEdit[];
  expanded?: boolean;
  selectedId?: string;
  busy?: boolean;
  error?: string;
  savedTemplate?: string;
  retryEdit?: { signature: string; requestId: string };
  retryConfirm?: { draftId: string; confirmedRevision: number };
}

export function useSessionDraft(sessionId: string, workspaceId: string) {
  const { t } = useTranslation('common');
  const client = useQueryClient();
  const hostId = useHostId();
  const { timeline } = useAgentRunSession();
  const running = timeline?.sessionId === sessionId && timeline.isRunning;
  const lastRun = timeline?.latestRun?.summary.agent_run_id;
  const api = sessionDraftApi(sessionId, hostId);
  const context = useWorkflowMainSessionContext(sessionId);
  const queryKey = ['workflow-management', hostId, 'draft', sessionId];
  const { data: store } = useQuery({
    queryKey: [...queryKey, 'editor'],
    enabled: false,
    initialData: () => createStore<LocalDraft>(() => ({ edits: [] })),
  });
  const local = useStore(store);
  const update = store.setState;
  const read = {
    queryKey,
    queryFn: ({ signal }: { signal: AbortSignal }) => api.get(signal),
    staleTime: 0,
    retry: false,
  };
  const query = useQuery({
    ...read,
    enabled: !local.busy,
    refetchInterval: (current) =>
      running || (current.state.data && !current.state.data.runId)
        ? 1500
        : false,
  });
  const latest = query.data;
  const refresh = query.refetch;
  useEffect(() => {
    if (lastRun && !running && !local.busy) void refresh();
  }, [lastRun, running, local.busy, refresh]);
  const merged = useMemo(
    () => (latest ? mergeDraft(latest, local.edits) : null),
    [latest, local.edits]
  );
  useEffect(() => {
    if (merged && merged.pending.length < local.edits.length)
      update({ edits: merged.pending });
  }, [merged, local.edits.length, update]);

  const runId = latest?.runId;
  const history = useQuery({
    queryKey: [
      'workflow-management',
      hostId,
      'history',
      sessionId,
      latest?.draftId ?? null,
    ],
    queryFn: ({ signal }) => api.history(signal),
    retry: false,
  });
  useEffect(() => {
    if (!runId && !latest?.draftId) return;
    void invalidateSessionDiscovery(client);
    for (const key of [
      ['workflow-management', hostId, 'context', sessionId],
      ['workflow-management', hostId, 'notifications', sessionId],
      sessionExecutorConfigKey(hostId, sessionId),
      workspaceSessionKeys.byWorkspace(workspaceId, hostId),
      ['project-sessions'],
    ])
      void client.invalidateQueries({ queryKey: key });
  }, [client, hostId, sessionId, workspaceId, runId, latest?.draftId]);

  async function execute(action: () => Promise<SessionDraft | null | void>) {
    if (store.getState().busy) return;
    update({ busy: true, error: undefined, savedTemplate: undefined });
    try {
      await client.cancelQueries({ queryKey, exact: true });
      const result = await action();
      if (result) {
        client.setQueryData<SessionDraft | null>(queryKey, (previous) =>
          previous?.draftId === result.draftId &&
          previous.revision > result.revision
            ? previous
            : result
        );
      } else if (result === null) {
        await client.fetchQuery(read);
      }
    } catch (error) {
      const conflict = error instanceof ApiError && error.statusCode === 409;
      const detail = error instanceof ApiError && error.error_data?.message;
      const message =
        typeof detail === 'string'
          ? detail
          : error instanceof Error
            ? error.message
            : String(error);
      update({
        error: conflict ? `${t('workflow.draft.changed')} ${message}` : message,
      });
      await client.fetchQuery(read).catch(() => null);
    } finally {
      update({ busy: false });
    }
  }

  const revision = latest && {
    draftId: latest.draftId,
    confirmedRevision: latest.revision,
  };
  const retryConfirm =
    revision &&
    revision.draftId === local.retryConfirm?.draftId &&
    revision.confirmedRevision === local.retryConfirm.confirmedRevision;
  return {
    local,
    latest,
    merged,
    expanded: !!local.expanded,
    retryConfirm,
    context: context.data,
    readError: query.error,
    refresh: query.refetch,
    history: history.data ?? [],
    discardDraft() {
      if (!revision || latest?.confirmationId || local.busy) return;
      void execute(async () => {
        await api.discard(revision);
        update({
          expanded: false,
          selectedId: undefined,
          edits: [],
          retryConfirm: undefined,
        });
        return null;
      });
    },
    archive(run: string) {
      void execute(async () => {
        await api.archive(run);
        update({
          expanded: false,
          selectedId: undefined,
          edits: [],
          retryConfirm: undefined,
        });
        await Promise.all(
          ['history', 'context', 'notifications'].map((key) =>
            client.invalidateQueries({
              queryKey: ['workflow-management', hostId, key, sessionId],
            })
          )
        );
        await invalidateSessionDiscovery(client);
        await client.invalidateQueries({
          queryKey: sessionExecutorConfigKey(hostId, sessionId),
        });
        return null;
      });
    },
    toggle(expanded: boolean) {
      update({ expanded });
    },
    select: (selectedId: string) => update({ selectedId }),
    stage(operation: DraftOperation, resolveConflict = false) {
      if (!latest || latest.runId || latest.confirmationId || local.busy)
        return;
      update({
        edits: stageEdit(local.edits, latest, operation, resolveConflict),
        error: undefined,
        savedTemplate: undefined,
      });
    },
    discard(operation?: DraftOperation) {
      update({
        edits: operation
          ? local.edits.filter(
              (item) => operationKey(item.operation) !== operationKey(operation)
            )
          : [],
        error: undefined,
      });
    },
    save() {
      if (
        !latest ||
        latest.runId ||
        latest.confirmationId ||
        !merged?.pending.length ||
        merged.conflicts.length
      )
        return;
      void execute(async () => {
        const payload = {
          draftId: latest.draftId,
          baseRevision: latest.revision,
          operations: merged.pending.map((item) => item.operation),
        };
        const signature = JSON.stringify(payload);
        const requestId =
          local.retryEdit?.signature === signature
            ? local.retryEdit.requestId
            : crypto.randomUUID();
        update({ retryEdit: { signature, requestId } });
        const result = await api.edit({ ...payload, requestId });
        update({ edits: [], retryEdit: undefined });
        return result;
      });
    },
    confirm() {
      if (!revision || latest?.runId || merged?.pending.length) return;
      void execute(async () => {
        update({ retryConfirm: revision, expanded: true });
        const result = await api.confirm(revision);
        update({ retryConfirm: undefined });
        return result;
      });
    },
    cancel() {
      const id = latest?.confirmationId;
      if (!id || latest.runId) return;
      void execute(async () => {
        const canceled = await api.cancel(id);
        update({ retryConfirm: undefined });
        void client.invalidateQueries({
          queryKey: ['workflow-management', hostId, 'context', sessionId],
        });
        return canceled ?? null;
      });
    },
    async saveTemplate(payload: Parameters<typeof api.template>[0]) {
      await api.template(payload);
      update({ savedTemplate: payload.name });
      void client.invalidateQueries({
        queryKey: workflowTemplateQueryKeys.host(hostId),
      });
      void refresh();
    },
  };
}
