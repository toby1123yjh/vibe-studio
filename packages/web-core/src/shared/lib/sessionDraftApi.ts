import type {
  DraftOperation,
  SessionDraft,
} from '@/features/workflow/model/sessionDraft';
import { handleApiResponse } from './api';
import { makeLocalApiRequest } from './localApiTransport';

type Revision = { draftId: string; confirmedRevision: number };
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
    template: (payload: Revision & { name: string }) =>
      post<{ id: string }>('template', payload),
  };
}
