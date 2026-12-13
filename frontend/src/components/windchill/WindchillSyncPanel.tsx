import { useEffect, useRef, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { AlertTriangle, Layers, Radar, RefreshCw } from 'lucide-react'
import { toast } from 'sonner'
import { ApiRequestError, startWindchillSync } from '@/api/client'
import type { WindchillSyncRun } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { timeAgo, useWindchillStatus } from '@/lib/windchill'
import { WindchillPullsDialog } from './WindchillPullsDialog'
import { cn } from '@/lib/utils'

function summary(run: WindchillSyncRun): string {
  if (run.status === 'running') return `Syncing… ${run.checked} checked`
  if (run.status === 'failed') return 'Last sync failed'
  if (run.added > 0)
    return `${run.added} new, ${run.changed} changed · ${timeAgo(run.finished_at ?? run.started_at)}`
  if (run.changed === 0) return `Up to date · ${timeAgo(run.finished_at ?? run.started_at)}`
  return `${run.changed} changed · ${timeAgo(run.finished_at ?? run.started_at)}`
}

/** Changes worth listing; who and when are implied by the run. */
const SHOWN_FIELDS = ['name', 'wc_revision', 'state', 'change_notice']

const FIELD_LABEL: Record<string, string> = {
  wc_revision: 'Revision',
  state: 'State',
  change_notice: 'Change notice',
  name: 'Name',
  wc_modified_by: 'Modified by',
  wc_modified: 'Last modified',
  wc_created_by: 'Created by',
}

/**
 * Sidebar panel under the Windchill tables: when the last sync ran, what it
 * found, and a Sync now button. When a run finishes, tables and the bell
 * refresh so new suspect flags show at once.
 */
export function WindchillSyncPanel() {
  const queryClient = useQueryClient()
  const { data: status } = useWindchillStatus()
  const wasRunning = useRef(false)
  const [pullsOpen, setPullsOpen] = useState(false)

  useEffect(() => {
    const running = !!status?.running
    if (wasRunning.current && !running) {
      queryClient.invalidateQueries({ queryKey: ['items'] })
      queryClient.invalidateQueries({ queryKey: ['item'] })
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      queryClient.invalidateQueries({ queryKey: ['notifications'] })
      queryClient.invalidateQueries({ queryKey: ['dashboard'] })
      queryClient.invalidateQueries({ queryKey: ['sharedDashboard'] })
      queryClient.invalidateQueries({ queryKey: ['windchillPulls'] })
      const run = status?.last_run
      if (run?.status === 'failed') toast.error(run.message ?? 'Windchill sync failed')
      else if (run)
        toast.success(
          run.changed === 0
            ? `Windchill sync: ${run.checked} checked, nothing changed`
            : `Windchill sync: ${run.changed} changed, ${
                run.flagged_links === 1 ? '1 link' : `${run.flagged_links} links`
              } flagged for review`
        )
    }
    wasRunning.current = running
  }, [status?.running, status?.last_run, queryClient])

  const sync = useMutation({
    mutationFn: startWindchillSync,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['windchillStatus'] }),
    onError: (e) =>
      toast.error(e instanceof ApiRequestError ? e.message : 'Could not start the sync'),
  })

  if (!status) return null
  if (!status.enabled) {
    return (
      <p className="px-2 py-1 text-xs text-muted-foreground">
        Windchill isn't connected. Values shown are from the last sync.
      </p>
    )
  }
  const run = status.last_run
  const running = status.running || sync.isPending

  return (
    <div className="px-2 py-1 flex items-center gap-1">
      <Popover>
        <PopoverTrigger asChild>
          <button
            className={cn(
              'flex-1 text-left text-xs truncate hover:underline',
              run?.status === 'failed' ? 'text-destructive-foreground' : 'text-muted-foreground'
            )}
            data-testid="windchill-sync-status"
          >
            {run?.status === 'failed' && <AlertTriangle className="inline h-3 w-3 mr-1" />}
            {run ? summary(run) : 'Not synced yet'}
          </button>
        </PopoverTrigger>
        <PopoverContent side="right" align="end" className="w-80 p-3 text-sm">
          <div className="font-medium">Windchill sync</div>
          <div className="text-xs text-muted-foreground mb-2">
            {status.server} · read-only ·{' '}
            {status.sync_minutes ? `every ${status.sync_minutes} min` : 'on demand only'}
          </div>
          {run ? <RunDetails run={run} /> : <p className="text-xs">No sync has run yet.</p>}
          <Button
            size="sm"
            variant="outline"
            className="mt-3 w-full"
            onClick={() => setPullsOpen(true)}
            data-testid="windchill-pulls-open"
          >
            <Layers className="h-3.5 w-3.5 mr-1" />
            Scheduled pulls
          </Button>
        </PopoverContent>
      </Popover>
      <Button
        size="sm"
        variant="ghost"
        className="h-7 px-2"
        disabled={running}
        onClick={() => sync.mutate()}
        title="Read every Windchill object again now"
      >
        <RefreshCw className={cn('h-3.5 w-3.5 mr-1', running && 'animate-spin')} />
        Sync now
      </Button>
      <WindchillPullsDialog
        open={pullsOpen}
        onOpenChange={setPullsOpen}
        syncMinutes={status.sync_minutes}
      />
    </div>
  )
}

function RunDetails({ run }: { run: WindchillSyncRun }) {
  const navigate = useNavigate()
  const changed = run.details.changed ?? []
  const missing = run.details.missing ?? []
  return (
    <div className="space-y-2 text-xs">
      <div>
        {run.trigger === 'manual' ? `Started by ${run.started_by}` : 'Scheduled'},{' '}
        {timeAgo(run.started_at)}
      </div>
      <div className="grid grid-cols-2 gap-x-3 gap-y-0.5">
        <span className="text-muted-foreground">Checked</span>
        <span>{run.checked}</span>
        {run.added > 0 && (
          <>
            <span className="text-muted-foreground">New, from scheduled pulls</span>
            <span>{run.added}</span>
          </>
        )}
        <span className="text-muted-foreground">Changed in Windchill</span>
        <span>{run.changed}</span>
        <span className="text-muted-foreground">Links flagged for review</span>
        <span className={run.flagged_links > 0 ? 'text-warning' : undefined}>
          {run.flagged_links}
        </span>
        {run.missing > 0 && (
          <>
            <span className="text-muted-foreground">No longer in Windchill</span>
            <span>{run.missing}</span>
          </>
        )}
        {run.errors > 0 && (
          <>
            <span className="text-muted-foreground">Could not read</span>
            <span>{run.errors}</span>
          </>
        )}
      </div>
      {run.message && <p className="text-destructive-foreground">{run.message}</p>}
      {changed.length > 0 && (
        <ul className="space-y-1 border-t pt-2">
          {changed.map((c) => (
            <li key={`${c.kind}-${c.number}`}>
              <span className="font-mono">{c.number}</span>{' '}
              <span className="text-muted-foreground">
                {c.fields
                  .filter((f) => SHOWN_FIELDS.includes(f.key))
                  .map(
                    (f) =>
                      `${FIELD_LABEL[f.key] ?? f.key} ${String(f.from ?? '–')} → ${String(f.to ?? '–')}`
                  )
                  .join('; ')}
              </span>{' '}
              <button
                className="inline-flex items-center gap-0.5 text-primary hover:underline"
                onClick={() => navigate(`/impact?focus=${c.item_id}`)}
                title="See every record that depends on this change"
              >
                <Radar className="h-3 w-3" />
                Impact
              </button>
            </li>
          ))}
        </ul>
      )}
      {missing.length > 0 && (
        <p className="border-t pt-2 text-muted-foreground">
          Not found: {missing.map((m) => m.number).join(', ')}
        </p>
      )}
    </div>
  )
}
