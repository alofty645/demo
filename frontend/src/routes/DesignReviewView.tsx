import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useParams } from 'react-router-dom'
import { toast } from 'sonner'
import { ArrowLeft, ArrowRight, Check, ExternalLink, LayoutDashboard, X } from 'lucide-react'
import { approveDesignDraft, getDesignDraft, rejectDesignDraft } from '@/api/client'
import type { DesignChange, DesignDraftDetail } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Textarea } from '@/components/ui/textarea'
import { joinNames } from '@/lib/approvals'
import { relativeTime } from '@/lib/editConflict'
import { cn } from '@/lib/utils'

const STATE_LABEL: Record<string, string> = {
  draft: 'Draft',
  in_review: 'Waiting on review',
  published: 'Live',
  discarded: 'Discarded',
}

const ACTION_STYLE: Record<DesignChange['action'], string> = {
  add: 'bg-success/15 text-success border-success/30',
  change: 'bg-primary/10 text-primary border-primary/30',
  remove: 'bg-destructive/10 text-destructive border-destructive/30',
}

const ACTION_LABEL: Record<DesignChange['action'], string> = {
  add: 'Added',
  change: 'Changed',
  remove: 'Removed',
}

const ELEMENT_LABEL: Record<string, string> = {
  chart: 'Chart',
  note: 'Commentary',
  order: 'Layout',
  name: 'Name',
  description: 'Description',
  owner: 'Owner',
  flow: 'Approvers',
  field: 'Column',
  format_rules: 'Formatting',
  problem: '',
}

const KIND_LABEL: Record<string, string> = {
  bar: 'Bar chart',
  pie: 'Pie chart',
  line: 'Progress line',
  table: 'Pivot table',
  trend: 'Trend',
  scatter: 'Scatter',
  kpi: 'Single number',
  history: 'Over time',
  note: 'Commentary',
}

/** Where the target's live view and the draft view are in the app. */
function targetLinks(d: DesignDraftDetail): { live: string; draft: string } | null {
  const t = d.target
  if (t.kind === 'table') {
    if (!t.slug) return null
    const live = `/t/${t.slug}?view=table`
    return { live, draft: `${live}&design=${d.draft.id}` }
  }
  const live =
    t.kind === 'dashboard' ? `/dashboards/${t.dashboard_id}` : t.slug ? `/t/${t.slug}` : null
  if (!live) return null
  return { live, draft: `${live}?draft=${d.draft.id}` }
}

/**
 * Review a design change (a dashboard's charts, commentary, name, owner or
 * approvers): each change with before and after, where it is in its flow,
 * and Approve / Reject.
 */
export function DesignReviewView() {
  const { id } = useParams<{ id: string }>()
  const queryClient = useQueryClient()
  const [comment, setComment] = useState('')
  const [rejectHint, setRejectHint] = useState(false)
  const { data, isLoading, error } = useQuery({
    queryKey: ['designDraft', id],
    queryFn: () => getDesignDraft(id!),
    enabled: !!id,
  })

  const done = (d: DesignDraftDetail, verb: string) => {
    queryClient.setQueryData(['designDraft', id], d)
    queryClient.invalidateQueries({ queryKey: ['my-work'] })
    queryClient.invalidateQueries({ queryKey: ['notifications'] })
    queryClient.invalidateQueries({ queryKey: ['dashboard'] })
    queryClient.invalidateQueries({ queryKey: ['sharedDashboard'] })
    // Table design: columns, formatting, owner, flow
    for (const key of ['itemType', 'formatRules', 'tableOwner', 'approvalFlows', 'designAudit']) {
      queryClient.invalidateQueries({ queryKey: [key] })
    }
    setComment('')
    toast.success(verb)
  }
  const approve = useMutation({
    mutationFn: () => approveDesignDraft(id!, comment.trim() || undefined),
    onSuccess: (d) =>
      done(d, d.draft.state === 'published' ? 'Approved: the changes are live' : 'Approved'),
    onError: (e: Error) => toast.error(e.message),
  })
  const reject = useMutation({
    mutationFn: () => rejectDesignDraft(id!, comment.trim()),
    onSuccess: (d) => done(d, `Sent back to ${d.draft.created_by}`),
    onError: (e: Error) => toast.error(e.message),
  })

  if (isLoading) return <div className="p-6 text-muted-foreground">Loading…</div>
  if (error || !data) {
    return <div className="p-6 text-destructive">Couldn't load the change: {String(error)}</div>
  }

  const { draft, target, changes } = data
  const links = targetLinks(data)
  const inReview = draft.state === 'in_review'

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b space-y-1">
        <Link
          to="/my-work"
          className="text-xs text-muted-foreground hover:text-foreground inline-flex items-center gap-1"
        >
          <ArrowLeft className="h-3 w-3" />
          My work
        </Link>
        <div className="flex items-center gap-3 flex-wrap">
          <LayoutDashboard className="h-5 w-5" />
          <h2 className="text-xl font-semibold">
            {target.kind === 'table'
              ? `Change to the ${target.name} table design`
              : `Change to the ${target.name} dashboard`}
          </h2>
          <Badge variant="outline">{STATE_LABEL[draft.state] ?? draft.state}</Badge>
          {links && (
            <div className="ml-auto flex gap-2">
              {draft.state !== 'published' && draft.state !== 'discarded' && (
                <Button size="sm" variant="outline" asChild>
                  <Link to={links.draft}>
                    <ExternalLink className="h-4 w-4 mr-1" />
                    See it with the changes
                  </Link>
                </Button>
              )}
              <Button size="sm" variant="ghost" asChild>
                <Link to={links.live}>Live view</Link>
              </Button>
            </div>
          )}
        </div>
        <p className="text-sm text-muted-foreground">
          Proposed by <strong className="text-foreground">{draft.created_by}</strong>
          {draft.submitted_at && ` · submitted ${relativeTime(draft.submitted_at)}`}
          {draft.closed_at &&
            draft.state === 'published' &&
            ` · live ${relativeTime(draft.closed_at)}`}
        </p>
        {draft.note && <p className="text-sm">“{draft.note}”</p>}
        {draft.state === 'draft' && draft.reject_comment && (
          <p className="text-sm text-destructive">
            Rejected by {draft.rejected_by}: “{draft.reject_comment}”
          </p>
        )}
      </div>

      <ScrollArea className="flex-1">
        <div className="p-4 grid gap-6 lg:grid-cols-[1fr_320px] max-w-6xl">
          <section className="space-y-3">
            <h3 className="text-sm font-medium text-muted-foreground">
              {changes.length === 1 ? '1 change' : `${changes.length} changes`}
            </h3>
            {changes.length === 0 && (
              <p className="text-sm text-muted-foreground">
                {draft.state === 'published'
                  ? 'These changes are live now.'
                  : 'Nothing differs from the live version.'}
              </p>
            )}
            {changes.map((c, i) => (
              <ChangeCard key={i} change={c} />
            ))}
          </section>

          <aside className="space-y-4">
            <div className="border rounded-xl p-3 space-y-2 bg-card">
              <h3 className="text-sm font-medium">Approval</h3>
              <ol className="space-y-2 text-sm">
                {data.steps.map((s, i) => {
                  const decided = data.decisions.filter(
                    (d) =>
                      d.step === i && (!draft.submitted_at || d.decided_at >= draft.submitted_at)
                  )
                  const current = inReview && i === draft.current_step
                  return (
                    <li key={i} className={cn('rounded-md p-2', current && 'bg-primary/5')}>
                      <div className="font-medium">
                        {data.steps.length > 1 && `${i + 1}. `}
                        {s.name}
                        <span className="text-xs text-muted-foreground font-normal">
                          {' '}
                          · {s.rule === 'all' ? 'everyone' : 'any one'}
                        </span>
                      </div>
                      <div className="text-xs text-muted-foreground">
                        {s.approvers.map((p) => p.name).join(', ') || 'Any approver'}
                      </div>
                      {decided.map((d, j) => (
                        <div key={j} className="text-xs mt-1">
                          {d.decision === 'approve' ? '✓' : '✗'} {d.user_name}
                          {d.comment && `: “${d.comment}”`}
                        </div>
                      ))}
                    </li>
                  )
                })}
              </ol>
              {inReview && data.waiting_on.length > 0 && (
                <p className="text-xs text-muted-foreground">
                  Waiting on{' '}
                  {data.steps[draft.current_step]?.rule === 'all'
                    ? data.waiting_on.join(', ')
                    : joinNames(data.waiting_on, 'or')}
                </p>
              )}
            </div>

            {inReview && (
              <div className="border rounded-xl p-3 space-y-2 bg-card">
                {data.can_decide ? (
                  <>
                    <Label htmlFor="design-comment">Comment</Label>
                    <Textarea
                      id="design-comment"
                      rows={3}
                      value={comment}
                      onChange={(e) => {
                        setComment(e.target.value)
                        setRejectHint(false)
                      }}
                      placeholder="Optional to approve; needed to reject"
                    />
                    {rejectHint && (
                      <p className="text-xs text-destructive">
                        Say why, so {draft.created_by} can fix it.
                      </p>
                    )}
                    <div className="flex gap-2">
                      <Button
                        className="flex-1"
                        onClick={() => approve.mutate()}
                        disabled={approve.isPending || reject.isPending}
                      >
                        <Check className="h-4 w-4 mr-1" />
                        Approve
                      </Button>
                      <Button
                        variant="outline"
                        className="flex-1"
                        onClick={() => (comment.trim() ? reject.mutate() : setRejectHint(true))}
                        disabled={approve.isPending || reject.isPending}
                      >
                        <X className="h-4 w-4 mr-1" />
                        Reject
                      </Button>
                    </div>
                  </>
                ) : (
                  <p className="text-sm text-muted-foreground">{data.decide_blocker}</p>
                )}
              </div>
            )}
          </aside>
        </div>
      </ScrollArea>
    </div>
  )
}

type ChartSide = {
  title: string
  kind: string
  config: Record<string, unknown>
  table?: { slug: string; name: string }
}

function ChangeCard({ change }: { change: DesignChange }) {
  if (change.element === 'problem') {
    return (
      <div className="border border-destructive/40 rounded-xl p-3 bg-destructive/5 text-sm text-destructive">
        {change.name}
      </div>
    )
  }
  return (
    <div className="border rounded-xl p-3 bg-card space-y-2">
      <div className="flex items-center gap-2 text-sm">
        <span
          className={cn(
            'text-xs rounded-full border px-2 py-0.5 font-medium',
            ACTION_STYLE[change.action]
          )}
        >
          {ACTION_LABEL[change.action]}
        </span>
        {(ELEMENT_LABEL[change.element] ?? change.element) !== change.name && (
          <span className="text-muted-foreground">
            {ELEMENT_LABEL[change.element] ?? change.element}
          </span>
        )}
        <span className="font-medium truncate">{change.name}</span>
      </div>
      <ChangeBody change={change} />
    </div>
  )
}

function ChangeBody({ change }: { change: DesignChange }) {
  const { element, before, after } = change
  if (element === 'chart' || element === 'note') {
    const b = before as ChartSide | null
    const a = after as ChartSide | null
    return (
      <div className="grid gap-2 sm:grid-cols-[1fr_auto_1fr] items-start text-sm">
        <ChartSideView side={b} other={a} empty="Not on the dashboard" />
        <ArrowRight className="h-4 w-4 text-muted-foreground mt-2 hidden sm:block" />
        <ChartSideView side={a} other={b} empty="Taken off the dashboard" />
      </div>
    )
  }
  if (element === 'order') {
    return (
      <div className="grid gap-2 sm:grid-cols-2 text-sm">
        <OrderList label="Before" items={before as string[]} />
        <OrderList label="After" items={after as string[]} />
      </div>
    )
  }
  if (element === 'flow') {
    const show = (v: unknown) =>
      ((v as { name: string; people: string[] }[]) ?? [])
        .map((s) => s.people.join(', '))
        .join(' → ')
    return <BeforeAfter before={show(before)} after={show(after)} />
  }
  if (element === 'field') {
    const show = (v: unknown) => {
      const f = v as { name: string; summary: string } | null
      return f ? `${f.name}: ${f.summary}` : ''
    }
    if (!before) return <div className="text-sm">{show(after)}</div>
    if (!after)
      return <div className="text-sm line-through text-muted-foreground">{show(before)}</div>
    return <BeforeAfter before={show(before)} after={show(after)} />
  }
  if (element === 'format_rules') {
    return (
      <div className="grid gap-2 sm:grid-cols-2 text-sm">
        <OrderList label="Before" items={((before as FormatRuleSide[]) ?? []).map(describeRule)} />
        <OrderList label="After" items={((after as FormatRuleSide[]) ?? []).map(describeRule)} />
      </div>
    )
  }
  if (element === 'owner') {
    const show = (v: unknown) => (v as { name?: string } | null)?.name ?? 'Nobody'
    return <BeforeAfter before={show(before)} after={show(after)} />
  }
  const show = (v: unknown) => (v == null || v === '' ? '(blank)' : String(v))
  return <BeforeAfter before={show(before)} after={show(after)} />
}

type FormatRuleSide = {
  field_key: string
  operator: string
  value?: unknown
  compare_to?: string
  color: string
  apply_to: string
}

const OPERATOR_WORDS: Record<string, string> = {
  lt: '<',
  lte: '≤',
  gt: '>',
  gte: '≥',
  eq: '=',
  ne: '≠',
  contains: 'contains',
  blank: 'is blank',
  not_blank: 'is not blank',
}

/** "result = Fail → red row" */
function describeRule(r: FormatRuleSide): string {
  const what = r.compare_to ?? (r.value === undefined ? '' : String(r.value))
  const cond = [r.field_key, OPERATOR_WORDS[r.operator] ?? r.operator, what]
    .filter(Boolean)
    .join(' ')
  return `${cond} → ${r.color} ${r.apply_to === 'row' ? 'row' : 'cell'}`
}

function BeforeAfter({ before, after }: { before: string; after: string }) {
  return (
    <div className="flex items-center gap-2 text-sm flex-wrap">
      <span className="line-through text-muted-foreground">{before}</span>
      <ArrowRight className="h-4 w-4 text-muted-foreground" />
      <span>{after}</span>
    </div>
  )
}

function OrderList({ label, items }: { label: string; items: string[] }) {
  return (
    <div>
      <div className="text-xs text-muted-foreground mb-1">{label}</div>
      <ol className="list-decimal pl-5 space-y-0.5">
        {items.map((t, i) => (
          <li key={i}>{t}</li>
        ))}
      </ol>
    </div>
  )
}

/** One side of a chart change: its title, kind, table and settings; changed lines marked. */
function ChartSideView({
  side,
  other,
  empty,
}: {
  side: ChartSide | null
  other: ChartSide | null
  empty: string
}) {
  if (!side) {
    return <div className="rounded-md border border-dashed p-2 text-muted-foreground">{empty}</div>
  }
  const isNote = side.kind === 'note'
  const differs = (a: unknown, b: unknown) =>
    other != null && JSON.stringify(a) !== JSON.stringify(b)
  const settings = Object.entries(side.config).filter(
    ([k]) => !(isNote && (k === 'text' || k === 'values' || k === 'rag_rules'))
  )
  return (
    <div className="rounded-md border p-2 space-y-1 min-w-0">
      <div className={cn('font-medium', differs(side.title, other?.title) && 'bg-primary/10')}>
        {side.title || (isNote ? 'Commentary' : 'Untitled chart')}
      </div>
      <div className="text-xs text-muted-foreground">
        <span className={cn(differs(side.kind, other?.kind) && 'bg-primary/10')}>
          {KIND_LABEL[side.kind] ?? side.kind}
        </span>
        {side.table && !isNote && ` · counts ${side.table.name}`}
      </div>
      {isNote && (
        <>
          <p
            className={cn(
              'whitespace-pre-wrap text-sm',
              differs(side.config.text, other?.config.text) && 'bg-primary/10'
            )}
          >
            {String(side.config.text ?? '')}
          </p>
          <div className="text-xs text-muted-foreground">
            {((side.config.values as { name: string; table: string; measure: string }[]) ?? [])
              .map((v) => `{${v.name}} = ${v.measure} of ${v.table}`)
              .join(' · ')}
          </div>
          {Array.isArray(side.config.rag_rules) && side.config.rag_rules.length > 0 && (
            <div
              className={cn(
                'text-xs text-muted-foreground',
                differs(side.config.rag_rules, other?.config.rag_rules) && 'bg-primary/10'
              )}
            >
              {side.config.rag_rules.length} colour rule
              {side.config.rag_rules.length === 1 ? '' : 's'}
            </div>
          )}
        </>
      )}
      {settings.length > 0 && (
        <dl className="text-xs grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5">
          {settings.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-muted-foreground">{k.replace(/_/g, ' ')}</dt>
              <dd className={cn('truncate', differs(v, other?.config[k]) && 'bg-primary/10')}>
                {typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean'
                  ? String(v)
                  : JSON.stringify(v)}
              </dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  )
}
