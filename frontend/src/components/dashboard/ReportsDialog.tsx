import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { toast } from 'sonner'
import {
  CalendarClock,
  Camera,
  FileText,
  Pause,
  Pencil,
  Play,
  Plus,
  RotateCw,
  Trash2,
} from 'lucide-react'
import {
  ApiRequestError,
  createReportSchedule,
  createReportSnapshot,
  deleteReportSchedule,
  deleteReportSnapshot,
  listReportSchedules,
  listReportSnapshots,
  runReportSchedule,
  updateReportSchedule,
} from '@/api/client'
import type { ChartFilter, ReportFrequency, ReportSchedule, ReportScheduleInput } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { describeFilter } from '@/lib/dashboard'
import { relativeTime } from '@/lib/editConflict'

const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
const FREQUENCIES: { value: ReportFrequency; label: string }[] = [
  { value: 'daily', label: 'Every day' },
  { value: 'weekdays', label: 'Every weekday (Mon to Fri)' },
  { value: 'weekly', label: 'Once a week' },
  { value: 'monthly', label: 'Once a month' },
]

function ordinal(n: number) {
  const s = ['th', 'st', 'nd', 'rd']
  const v = n % 100
  return `${n}${s[(v - 20) % 10] ?? s[v] ?? s[0]}`
}

/** "Every Monday at 07:30 (Europe/London)" */
function describeSchedule(s: ReportSchedule) {
  const when =
    s.frequency === 'daily'
      ? 'Every day'
      : s.frequency === 'weekdays'
        ? 'Every weekday'
        : s.frequency === 'weekly'
          ? `Every ${WEEKDAYS[(s.weekday ?? 1) - 1]}`
          : `On the ${ordinal(s.day_of_month ?? 1)} of each month`
  return `${when} at ${s.time_of_day} (${s.timezone})`
}

function localTime(iso: string) {
  return new Date(iso).toLocaleString(undefined, {
    weekday: 'short',
    day: 'numeric',
    month: 'short',
    hour: '2-digit',
    minute: '2-digit',
  })
}

/**
 * Scheduled reports for a shared dashboard: schedules that keep a snapshot of
 * the dashboard at a set time, and the snapshots kept so far.
 */
export function ReportsDialog({
  open,
  onOpenChange,
  dashboardId,
  filters,
  nameOf,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  dashboardId: string
  /** The dashboard filters shown now, offered for new schedules and snapshots */
  filters: ChartFilter[]
  nameOf: (key: string) => string
}) {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<ReportSchedule | 'new' | null>(null)
  const { data: schedules = [] } = useQuery({
    queryKey: ['reportSchedules', dashboardId],
    queryFn: () => listReportSchedules(dashboardId),
    enabled: open,
  })
  const { data: snapshots = [] } = useQuery({
    queryKey: ['reportSnapshots', dashboardId],
    queryFn: () => listReportSnapshots(dashboardId),
    enabled: open,
  })
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['reportSchedules', dashboardId] })
    queryClient.invalidateQueries({ queryKey: ['reportSnapshots', dashboardId] })
  }
  const describe = (fs: ChartFilter[]) =>
    fs.length ? fs.map((f) => describeFilter(nameOf, f)).join(' · ') : 'No filters'

  const keepNow = useMutation({
    mutationFn: () => createReportSnapshot(dashboardId, filters),
    onSuccess: () => {
      refresh()
      toast.success('Snapshot kept')
    },
    onError: (e: Error) => toast.error(e.message),
  })
  const runNow = useMutation({
    mutationFn: (s: ReportSchedule) => runReportSchedule(dashboardId, s.id),
    onSuccess: (_, s) => {
      refresh()
      toast.success(`Took "${s.name}" now`)
    },
    onError: (e: Error) => toast.error(e.message),
  })
  const toggle = useMutation({
    mutationFn: (s: ReportSchedule) =>
      updateReportSchedule(dashboardId, s.id, { enabled: !s.enabled }),
    onSuccess: refresh,
    onError: (e: Error) => toast.error(e.message),
  })
  const removeSchedule = useMutation({
    mutationFn: (s: ReportSchedule) => deleteReportSchedule(dashboardId, s.id),
    onSuccess: refresh,
    onError: (e: Error) => toast.error(e.message),
  })
  const removeSnapshot = useMutation({
    mutationFn: (snapshotId: string) => deleteReportSnapshot(snapshotId),
    onSuccess: refresh,
    onError: (e: Error) => toast.error(e.message),
  })

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (!o) setEditing(null)
        onOpenChange(o)
      }}
    >
      <DialogContent className="max-w-2xl max-h-[85vh] overflow-auto">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <CalendarClock className="h-5 w-5" />
            Scheduled reports
          </DialogTitle>
          <DialogDescription>
            A schedule keeps a copy of this dashboard, with its own filters, at a set time. Kept
            reports never change, so you can compare this week with last. Email is off until IT
            connects mail; the owner gets a notification here instead.
          </DialogDescription>
        </DialogHeader>

        {editing ? (
          <ScheduleForm
            dashboardId={dashboardId}
            schedule={editing === 'new' ? null : editing}
            filtersNow={filters}
            describe={describe}
            onDone={() => {
              setEditing(null)
              refresh()
            }}
          />
        ) : (
          <div className="space-y-6">
            <section className="space-y-2">
              <div className="flex items-center justify-between">
                <h3 className="text-sm font-medium">Schedules</h3>
                <Button size="sm" variant="outline" onClick={() => setEditing('new')}>
                  <Plus className="h-4 w-4 mr-1" />
                  New schedule
                </Button>
              </div>
              {schedules.length === 0 && (
                <p className="text-sm text-muted-foreground">
                  No schedules yet. For example: every Monday at 07:30 for the weekly programme
                  review.
                </p>
              )}
              {schedules.map((s) => (
                <div key={s.id} className="rounded-md border p-3 text-sm space-y-1">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="font-medium flex items-center gap-2">
                        {s.name}
                        {!s.enabled && <Badge variant="secondary">Paused</Badge>}
                      </div>
                      <div className="text-muted-foreground">{describeSchedule(s)}</div>
                    </div>
                    <div className="flex shrink-0">
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        aria-label="Take it now"
                        title="Take it now"
                        onClick={() => runNow.mutate(s)}
                        disabled={runNow.isPending}
                      >
                        <RotateCw className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        aria-label={s.enabled ? 'Pause' : 'Resume'}
                        title={s.enabled ? 'Pause' : 'Resume'}
                        onClick={() => toggle.mutate(s)}
                      >
                        {s.enabled ? (
                          <Pause className="h-3.5 w-3.5" />
                        ) : (
                          <Play className="h-3.5 w-3.5" />
                        )}
                      </Button>
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        aria-label="Edit"
                        title="Edit"
                        onClick={() => setEditing(s)}
                      >
                        <Pencil className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        aria-label="Delete"
                        title="Delete (kept reports stay)"
                        onClick={() => {
                          if (window.confirm(`Delete the schedule "${s.name}"?`))
                            removeSchedule.mutate(s)
                        }}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>
                  <div className="text-xs text-muted-foreground">
                    {describe(s.filters)}
                    {s.recipients.length > 0 &&
                      ` · For ${s.recipients.length} ${s.recipients.length === 1 ? 'person' : 'people'} once email is on`}
                  </div>
                  <div className="text-xs text-muted-foreground">
                    {s.next_run_at ? `Next: ${localTime(s.next_run_at)}` : 'Not scheduled'}
                    {s.last_run_at && ` · Last: ${relativeTime(s.last_run_at)}`}
                  </div>
                  {s.last_error && (
                    <div className="text-xs text-destructive">Last run failed: {s.last_error}</div>
                  )}
                </div>
              ))}
            </section>

            <section className="space-y-2">
              <div className="flex items-center justify-between">
                <h3 className="text-sm font-medium">Kept reports</h3>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => keepNow.mutate()}
                  disabled={keepNow.isPending}
                  title={`Keep the dashboard as it is now (${describe(filters)})`}
                >
                  <Camera className="h-4 w-4 mr-1" />
                  Keep a snapshot now
                </Button>
              </div>
              {snapshots.length === 0 && (
                <p className="text-sm text-muted-foreground">Nothing kept yet.</p>
              )}
              <ul className="divide-y rounded-md border">
                {snapshots.map((n) => (
                  <li key={n.id} className="flex items-center gap-2 px-3 py-2 text-sm">
                    <FileText className="h-4 w-4 text-muted-foreground shrink-0" />
                    <Link
                      to={`/dashboards/${dashboardId}/reports/${n.id}`}
                      className="flex-1 min-w-0 hover:underline"
                      onClick={() => onOpenChange(false)}
                    >
                      <span className="font-medium">{localTime(n.created_at)}</span>
                      <span className="text-muted-foreground">
                        {' · '}
                        {n.schedule_name ?? (n.schedule_id ? 'Schedule' : 'Kept by hand')}
                        {n.created_by && ` · ${n.created_by}`}
                        {n.filters.length > 0 && ` · ${describe(n.filters)}`}
                      </span>
                    </Link>
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-7 w-7 shrink-0"
                      aria-label="Delete kept report"
                      onClick={() => {
                        if (window.confirm('Delete this kept report?')) removeSnapshot.mutate(n.id)
                      }}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}

function ScheduleForm({
  dashboardId,
  schedule,
  filtersNow,
  describe,
  onDone,
}: {
  dashboardId: string
  schedule: ReportSchedule | null
  filtersNow: ChartFilter[]
  describe: (fs: ChartFilter[]) => string
  onDone: () => void
}) {
  const browserTz = Intl.DateTimeFormat().resolvedOptions().timeZone
  const [name, setName] = useState(schedule?.name ?? '')
  const [frequency, setFrequency] = useState<ReportFrequency>(schedule?.frequency ?? 'weekly')
  const [time, setTime] = useState(schedule?.time_of_day ?? '07:30')
  const [weekday, setWeekday] = useState(String(schedule?.weekday ?? 1))
  const [day, setDay] = useState(String(schedule?.day_of_month ?? 1))
  const [timezone, setTimezone] = useState(schedule?.timezone ?? browserTz)
  const [useFiltersNow, setUseFiltersNow] = useState(!schedule)
  const [recipients, setRecipients] = useState((schedule?.recipients ?? []).join(', '))
  const [errors, setErrors] = useState<Record<string, string>>({})

  const save = useMutation({
    mutationFn: () => {
      const input: ReportScheduleInput = {
        name: name.trim(),
        frequency,
        time_of_day: time,
        weekday: frequency === 'weekly' ? Number(weekday) : null,
        day_of_month: frequency === 'monthly' ? Number(day) : null,
        timezone: timezone.trim(),
        recipients: recipients
          .split(/[,;\s]+/)
          .map((r) => r.trim())
          .filter(Boolean),
        ...(useFiltersNow ? { filters: filtersNow } : {}),
      }
      return schedule
        ? updateReportSchedule(dashboardId, schedule.id, input)
        : createReportSchedule(dashboardId, input)
    },
    onSuccess: (s) => {
      toast.success(
        s.next_run_at ? `Saved. Next report ${localTime(s.next_run_at)}` : 'Saved (paused)'
      )
      onDone()
    },
    onError: (e: Error) => {
      if (e instanceof ApiRequestError && e.details) {
        setErrors(e.details as Record<string, string>)
      }
      toast.error(e.message)
    },
  })

  const err = (k: string) => errors[k] && <p className="text-xs text-destructive">{errors[k]}</p>

  return (
    <form
      className="space-y-4"
      onSubmit={(e) => {
        e.preventDefault()
        setErrors({})
        save.mutate()
      }}
    >
      <div className="space-y-1.5">
        <Label htmlFor="report-name">Name</Label>
        <Input
          id="report-name"
          value={name}
          placeholder="Weekly programme review"
          onChange={(e) => setName(e.target.value)}
          autoFocus
        />
        {err('name')}
      </div>
      <div className="grid grid-cols-2 gap-3">
        <div className="space-y-1.5">
          <Label>How often</Label>
          <Select value={frequency} onValueChange={(v) => setFrequency(v as ReportFrequency)}>
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {FREQUENCIES.map((f) => (
                <SelectItem key={f.value} value={f.value}>
                  {f.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {frequency === 'weekly' && (
          <div className="space-y-1.5">
            <Label>On</Label>
            <Select value={weekday} onValueChange={setWeekday}>
              <SelectTrigger>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {WEEKDAYS.map((d, i) => (
                  <SelectItem key={d} value={String(i + 1)}>
                    {d}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}
        {frequency === 'monthly' && (
          <div className="space-y-1.5">
            <Label htmlFor="report-day">Day of the month</Label>
            <Input
              id="report-day"
              type="number"
              min={1}
              max={28}
              value={day}
              onChange={(e) => setDay(e.target.value)}
            />
            {err('day_of_month')}
          </div>
        )}
        <div className="space-y-1.5">
          <Label htmlFor="report-time">At</Label>
          <Input
            id="report-time"
            type="time"
            value={time}
            onChange={(e) => setTime(e.target.value)}
          />
          {err('time_of_day')}
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="report-tz">Time zone</Label>
          <Input id="report-tz" value={timezone} onChange={(e) => setTimezone(e.target.value)} />
          {err('timezone')}
        </div>
      </div>

      <div className="space-y-1.5">
        <Label>Filters</Label>
        {schedule && (
          <p className="text-sm text-muted-foreground">Saved: {describe(schedule.filters)}</p>
        )}
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            className="accent-foreground"
            checked={useFiltersNow}
            onChange={(e) => setUseFiltersNow(e.target.checked)}
          />
          {schedule ? 'Replace with the filters shown now: ' : 'Use the filters shown now: '}
          <span className="text-muted-foreground">{describe(filtersNow)}</span>
        </label>
        {err('filters')}
      </div>

      <div className="space-y-1.5">
        <Label htmlFor="report-recipients">Send to (optional)</Label>
        <Textarea
          id="report-recipients"
          rows={2}
          placeholder="name@company.com, other@company.com"
          value={recipients}
          onChange={(e) => setRecipients(e.target.value)}
        />
        <p className="text-xs text-muted-foreground">
          Kept for when IT connects email. Until then reports are kept here and you get a
          notification.
        </p>
        {err('recipients')}
      </div>

      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" onClick={onDone}>
          Cancel
        </Button>
        <Button type="submit" disabled={save.isPending || !name.trim()}>
          {schedule ? 'Save' : 'Create schedule'}
        </Button>
      </div>
    </form>
  )
}
