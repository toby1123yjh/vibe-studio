import { createRoot } from 'react-dom/client';
import { useState } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@/i18n';
import '@/app/styles/new/index.css';
import '../../../ui/src/styles/tokens.css';
import { AppNavigationProvider } from '@/shared/hooks/useAppNavigation';
import { AppShellProjectsProvider } from '@/shared/hooks/useAppShellProjects';
import { SessionWorkflow } from '@/features/workflow/ui/SessionWorkflow';
import { AgentRunSessionProvider } from '@/features/agent-runtime/model/AgentRunSessionContext';

function Conversation() {
  const [id, setId] = useState('S1');
  return (
    <div className="@container flex h-screen flex-col">
      <div className="session-workflow-layout">
        <AgentRunSessionProvider sessionId={id}>
          <SessionWorkflow key={id} workspaceId="workspace" sessionId={id} />
        </AgentRunSessionProvider>
        <main>
          <button onClick={() => setId(id === 'S1' ? 'S2' : 'S1')}>{id}</button>
          <input aria-label="Chat" />
        </main>
      </div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(
  <QueryClientProvider client={new QueryClient()}>
    <AppNavigationProvider value={{} as never}>
      <AppShellProjectsProvider value={{ deployment: 'local' } as never}>
        <Conversation />
      </AppShellProjectsProvider>
    </AppNavigationProvider>
  </QueryClientProvider>
);
