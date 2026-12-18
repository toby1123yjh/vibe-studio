import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useMutation, useQuery } from '@tanstack/react-query';
import { ArrowUpRight, History, Plus, Trash2 } from 'lucide-react';
import { Button } from '@vibe/ui/components/Button';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from '@vibe/ui/components/KeyboardDialog';
import { Switch } from '@vibe/ui/components/Switch';
import { useHostId } from '@/shared/providers/HostIdProvider';
import { useAppNavigation } from '@/shared/hooks/useAppNavigation';
import {
  workflowLibraryApi,
  type HistoryItem,
  type SavedWorkflow,
} from '@/shared/lib/sessionDraftApi';
import { workflowNodeStatusKey } from './workflowI18n';

export function RunHistory({
  items,
  onSave,
}: {
  items: HistoryItem[];
  onSave?: (item: HistoryItem) => void;
}) {
  const { t, i18n } = useTranslation('common');
  const navigation = useAppNavigation();
  return (
    <details className="min-w-0 text-sm">
      <summary className="cursor-pointer py-2">
        <History className="mr-1 inline" size={15} aria-hidden />
        {t('workflow.library.history')} ({items.length})
      </summary>
      <div className="max-h-52 overflow-auto">
        {items.map((item) => (
          <div
            key={item.runId}
            className="flex items-center gap-1 border-t border-secondary"
          >
            <Button
              variant="ghost"
              className="min-w-0 flex-1 justify-start px-1"
              title={item.name}
              onClick={() =>
                navigation.goToProjectWorkflowRun(item.projectId, item.runId)
              }
            >
              <span className="min-w-0 flex-1 text-left">
                <span className="block truncate">{item.name}</span>
                <span className="text-low">
                  {new Date(item.createdAt).toLocaleString(
                    i18n.resolvedLanguage
                  )}{' '}
                  ·{' '}
                  {t(
                    `workflow.runStatus.${workflowNodeStatusKey(item.status)}`
                  )}
                </span>
              </span>
              <ArrowUpRight size={14} aria-hidden />
            </Button>
            {onSave && item.draftId && (
              <Button size="sm" variant="link" onClick={() => onSave(item)}>
                {t('buttons.save')}
              </Button>
            )}
          </div>
        ))}
      </div>
    </details>
  );
}

export function WorkflowLibrarySettings({
  workflowId,
}: {
  workflowId: string;
}) {
  const { t } = useTranslation('common');
  const host = useHostId();
  const api = workflowLibraryApi(workflowId, host);
  const info = useQuery({
    queryKey: ['workflow-library', host, workflowId],
    queryFn: ({ signal }) => api.read(signal),
  });
  const access = useMutation({
    mutationFn: api.update,
    onSuccess: async () => {
      await info.refetch();
    },
  });
  const error = access.error ?? info.error;
  return (
    <div className="vk-workflow-directory__external-access">
      <label className="flex min-h-9 items-center justify-between gap-3 text-base text-normal">
        {t('workflow.library.callable')}
        <Switch
          checked={!!info.data?.callable}
          disabled={!info.data || access.isPending}
          onCheckedChange={(value) => access.mutate(value)}
        />
      </label>
      {error && (
        <p role="alert" className="text-sm text-error">
          {error.message}
        </p>
      )}
      {info.data && <RunHistory items={info.data.history} />}
    </div>
  );
}

export function SaveWorkflowDialog({
  initial,
  onSave,
  onClose,
}: {
  initial: SavedWorkflow;
  onSave: (workflow: SavedWorkflow) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation('common');
  const [name, setName] = useState(initial.name);
  const [description, setDescription] = useState(initial.description);
  const [parameters, setParameters] = useState(
    Object.entries(initial.parameters)
  );
  const [callable, setCallable] = useState(initial.callable);
  const save = useMutation({ mutationFn: onSave, onSuccess: onClose });
  const valid =
    !!name.trim() &&
    parameters.every(
      ([key, value]) => /^[\p{L}\p{N}_-]+$/u.test(key) && value.trim()
    ) &&
    new Set(parameters.map(([key]) => key)).size === parameters.length;
  const inputClass =
    'w-full min-w-0 rounded border border-secondary bg-primary p-2 text-base text-normal';
  return (
    <Dialog
      open
      role="dialog"
      aria-modal="true"
      aria-label={t('workflow.library.save')}
      onOpenChange={(open) => {
        if (!open && !save.isPending) onClose();
      }}
    >
      <DialogContent className="max-h-[85dvh] max-w-[min(30rem,94vw)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{t('workflow.library.save')}</DialogTitle>
        </DialogHeader>
        <form
          className="space-y-3"
          onSubmit={(event) => {
            event.preventDefault();
            if (valid && !save.isPending)
              save.mutate({
                ...initial,
                name: name.trim(),
                description: description.trim(),
                parameters: Object.fromEntries(parameters),
                callable,
              });
          }}
        >
          <label className="block">
            {t('workflow.editor.workflowNamePlaceholder')}
            <input
              required
              className={inputClass}
              placeholder={t('workflow.editor.workflowNamePlaceholder')}
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </label>
          <label className="block">
            {t('workflow.library.description')}
            <textarea
              rows={2}
              className={inputClass}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </label>
          <div className="space-y-2">
            {parameters.map((pair, index) => (
              <div key={index} className="flex items-center gap-1">
                {pair.map((value, column) => {
                  const label =
                    column === 0
                      ? t('workflow.library.parameter')
                      : t('workflow.library.original');
                  return (
                    <input
                      key={column}
                      className={inputClass}
                      aria-label={label}
                      placeholder={label}
                      value={value}
                      onChange={(event) => {
                        const next = parameters.slice();
                        next[index] =
                          column === 0
                            ? [event.target.value, pair[1]]
                            : [pair[0], event.target.value];
                        setParameters(next);
                      }}
                    />
                  );
                })}
                <Button
                  type="button"
                  size="icon"
                  variant="icon"
                  aria-label={t('workflow.library.remove')}
                  title={t('workflow.library.remove')}
                  onClick={() =>
                    setParameters(
                      parameters.filter((_, position) => position !== index)
                    )
                  }
                >
                  <Trash2 size={15} />
                </Button>
              </div>
            ))}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setParameters([...parameters, ['', '']])}
            >
              <Plus size={15} />
              {t('workflow.library.add')}
            </Button>
          </div>
          <label className="flex items-center justify-between gap-2">
            {t('workflow.library.callable')}
            <Switch checked={callable} onCheckedChange={setCallable} />
          </label>
          {save.error && (
            <p role="alert" className="text-error">
              {save.error.message}
            </p>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              disabled={save.isPending}
              onClick={onClose}
            >
              {t('buttons.cancel')}
            </Button>
            <Button type="submit" loading={save.isPending} disabled={!valid}>
              {t('buttons.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
