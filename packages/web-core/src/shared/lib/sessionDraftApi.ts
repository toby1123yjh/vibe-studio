import type {
  DraftOperation,
  SessionDraft,
  WorkflowProposal,
} from '@/features/workflow/model/sessionDraft';
import { handleApiResponse } from './api';
import { makeLocalApiRequest } from './localApiTransport';

type Revision = { draftId: string; confirmedRevision: number };
export type SavedWorkflow = Revision & WorkflowProposal & { callable: boolean };
export type HistoryItem = {
  runId: string;
  name: string;
  status: string;
  projectId: string;
  createdAt: string;
  draftId: string | null;
  revision: number | null;
};

export function workflowLibraryApi(id: string, hostId: string | null) {
  const path = `/api/workflow-management/library/${encodeURIComponent(id)}`;
  const scope = { hostScope: 'explicit', hostId } as const;
  return {
    read: async (signal: AbortSignal) =>
      handleApiResponse<{ callable: boolean; history: HistoryItem[] }>(
        await makeLocalApiRequest(path, { ...scope, signal })
      ),
    update: async (callable: boolean) =>
      handleApiResponse<{ callable: boolean }>(
        await makeLocalApiRequest(path, {
          ...scope,
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ callable }),
        })
      ),
  };
}
type EditRequest = {
  draftId: string;
  baseRevision: number;
  requestId: string;
  operations: DraftOperation[];
};

export function sessionDraftApi(sessionId: string, hostId: string | null) {
  const url = `/api/workflow-management/sessions/${encodeURIComponent(sessionId)}/draft`;
  const scope = { hostScope: 'explicit', hostId } as const;
  async function post<Result>(action: string, body: object) {
    return handleApiResponse<Result>(
      await makeLocalApiRequest(`${url}/${action}`, {
        ...scope,
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      })
    );
  }
  return {
    get: async (signal: AbortSignal) =>
      handleApiResponse<SessionDraft | null>(
        await makeLocalApiRequest(url, { ...scope, signal })
      ),
    open: () => post<SessionDraft | null>('open', {}),
    edit: (payload: EditRequest) => post<SessionDraft>('edit', payload),
    confirm: (payload: Revision) => post<SessionDraft>('confirm', payload),
    cancel: (confirmationId: string) =>
      post<SessionDraft | null>('cancel', { confirmationId }),
    history: async (signal: AbortSignal) =>
      handleApiResponse<HistoryItem[]>(
        await makeLocalApiRequest(`${url}/history`, { ...scope, signal })
      ),
    archive: (runId: string) =>
      post<{ archived: boolean }>('archive', { runId }),
    discard: (payload: Revision) =>
      post<{ discarded: boolean }>('discard', payload),
    template: (payload: SavedWorkflow) =>
      post<{ id: string }>('template', payload),
  };
}
