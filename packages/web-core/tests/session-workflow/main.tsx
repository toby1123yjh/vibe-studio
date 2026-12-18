import { createRoot } from 'react-dom/client';
import { useState } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@/i18n';
import '@/app/styles/new/index.css';
import '../../../ui/src/styles/tokens.css';
import { AppNavigationProvider } from '@/shared/hooks/useAppNavigation';
import { AppShellProjectsProvider } from '@/shared/hooks/useAppShellProjects';
import { SessionWorkflow } from '@/features/workflow/ui/SessionWorkflow';
import { WorkflowLibrarySettings } from '@/features/workflow/ui/WorkflowLibrary';
import { AgentRunSessionProvider } from '@/features/agent-runtime/model/AgentRunSessionContext';

function Conversation() {
  const [id, setId] = useState('S1');
  const [summaryHost, setSummaryHost] = useState<HTMLDivElement | null>(null);
  return (
    <div className="@container flex h-screen flex-col">
      <div className="session-workflow-layout">
        <AgentRunSessionProvider sessionId={id}>
          <SessionWorkflow
            key={id}
            workspaceId="workspace"
            sessionId={id}
            summaryHost={summaryHost}
          />
        </AgentRunSessionProvider>
        <main className="flex min-w-0 flex-col">
          <div className="flex-1">
            <button onClick={() => setId(id === 'S1' ? 'S2' : 'S1')}>
              {id}
            </button>
          </div>
          <div
            className="@container flex flex-col gap-1"
            data-chatbox-container
          >
            <div className="empty:hidden" ref={setSummaryHost} />
            <input aria-label="Chat" />
          </div>
        </main>
      </div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(
  <QueryClientProvider client={new QueryClient()}>
    <AppNavigationProvider
      value={
        {
          goToProjectWorkflowRun: (project: string, run: string) => {
            window.location.hash = `${project}/${run}`;
          },
        } as never
      }
    >
      <AppShellProjectsProvider value={{ deployment: 'local' } as never}>
        {window.location.search === '?library' ? (
          <WorkflowLibrarySettings workflowId="W1" />
        ) : (
          <Conversation />
        )}
      </AppShellProjectsProvider>
    </AppNavigationProvider>
  </QueryClientProvider>
);
