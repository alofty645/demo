import { ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import {
  AlertTriangle,
  ClipboardCheck,
  Inbox,
  LayoutDashboard,
  Link2Off,
  PencilLine,
} from 'lucide-react'
import { getMyWork } from '@/api/client'
import type { DesignDraftSummary, PendingApproval, WorkItem } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { useCurrentUser } from '@/lib/actor'
import { joinNames } from '@/lib/approvals'
import { relativeTime } from '@/lib/editConflict'
import { ISSUE_LABELS } from '@/lib/quality'
import { tableIcon } from '@/lib/tableIcons'
import { cn } from '@/lib/utils'

/**
 * An engineer's home page: approvals waiting on them, then the records they own
 * (directly or through a group) that need attention. Every row opens the record
 * in its table.
 */
export function MyWorkView() {
  const navigate = useNavigate()
  const me = useCurrentUser()
  const { data, isLoading } = useQuery({ queryKey: ['my-work'], queryFn: getMyWork })

  const openRecord = (slug: string, id: string) => navigate(`/t/${slug}?view=table&item=${id}`)
  const counts = data?.counts

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex items-center gap-3">
        <ClipboardCheck className="h-5 w-5" />
        <h2 className="text-xl font-semibold">My work</h2>
        {me && <span className="text-sm text-muted-foreground">{me.name}</span>}
        {counts && (
          <span className="ml-auto text-sm text-muted-foreground">
            You own {counts.owned} record{counts.owned === 1 ? '' : 's'}
          </span>
        )}
      </div>

      <ScrollArea className="flex-1">
        <div className="p-4 space-y-6 max-w-5xl">
          {counts && (
            <div className="grid grid-cols-4 gap-3">
              <Tile
                label="Waiting on you"
                value={counts.waiting + counts.design_waiting}
                tone="blue"
                href="#waiting"
              />
              <Tile label="Suspect links" value={counts.suspect} tone="amber" href="#suspect" />
              <Tile label="Breaking a rule" value={counts.problems} tone="red" href="#problems" />
              <Tile label="In progress" value={counts.in_progress} href="#in-progress" />
            </div>
          )}

          {isLoading && <p className="text-sm text-muted-foreground">Loading…</p>}

          {data && (
            <>
              <Section
                id="waiting"
                icon={<Inbox className="h-4 w-4" />}
                title="Waiting on you"
                count={counts!.waiting}
                empty="Nothing to approve."
              >
                {data.waiting.map((p) => (
                  <ApprovalRow
                    key={p.item.id}
                    p={p}
                    onOpen={() => navigate(`/approvals/review/${p.item.id}`)}
                  />
                ))}
              </Section>

              {counts!.design_waiting > 0 && (
                <Section
                  id="design-waiting"
                  icon={<LayoutDashboard className="h-4 w-4" />}
                  title="Dashboard and table changes to review"
                  hint="Nobody sees these changes until they are approved."
                  count={counts!.design_waiting}
                  empty=""
                >
                  {data.design_waiting.map((d) => (
                    <DesignRow
                      key={d.id}
                      d={d}
                      onOpen={() => navigate(`/design-reviews/${d.id}`)}
                    />
                  ))}
                </Section>
              )}

              <Section
                id="suspect"
                icon={<Link2Off className="h-4 w-4" />}
                title="Suspect links to check"
                hint="Something these records link to has changed. Check each one still fits, then clear the flag."
                count={counts!.suspect}
                empty="No suspect links on your records."
              >
                {data.suspect.map((w) => (
                  <WorkRow key={w.id} w={w} onOpen={() => openRecord(w.type_slug, w.id)}>
                    <span className="text-amber-500">
                      {w.suspect_links} suspect link{w.suspect_links === 1 ? '' : 's'}
                    </span>
                  </WorkRow>
                ))}
              </Section>

              <Section
                id="problems"
                icon={<AlertTriangle className="h-4 w-4" />}
                title="Breaking a rule"
                count={counts!.problems}
                empty="All your records pass their column rules."
              >
                {data.problems.map((w) => (
                  <WorkRow key={w.id} w={w} onOpen={() => openRecord(w.type_slug, w.id)}>
                    <span className="text-red-400">
                      {w.problems
                        .map((p) => `${p.field_name}: ${ISSUE_LABELS[p.kind].toLowerCase()}`)
                        .join('; ')}
                    </span>
                  </WorkRow>
                ))}
              </Section>

              <Section
                id="in-progress"
                icon={<PencilLine className="h-4 w-4" />}
                title="In progress"
                hint="Your records in Draft or In Review."
                count={counts!.in_progress}
                empty="No drafts or reviews open."
              >
                {data.in_progress.map((w) => (
                  <WorkRow key={w.id} w={w} onOpen={() => openRecord(w.type_slug, w.id)}>
                    <span className="text-muted-foreground">
                      changed {relativeTime(w.updated_at)}
                    </span>
                  </WorkRow>
                ))}
              </Section>
            </>
          )}
        </div>
      </ScrollArea>
    </div>
  )
}

function Tile({
  label,
  value,
  tone,
  href,
}: {
  label: string
  value: number
  tone?: 'blue' | 'amber' | 'red'
  href: string
}) {
  const color =
    value === 0
      ? 'text-muted-foreground'
      : tone === 'red'
        ? 'text-red-400'
        : tone === 'amber'
          ? 'text-amber-500'
          : tone === 'blue'
            ? 'text-sky-400'
            : 'text-foreground'
  return (
    <a href={href} className="rounded-lg border bg-card p-3 hover:bg-accent/50 block">
      <div className={cn('text-2xl font-semibold tabular-nums', color)}>{value}</div>
      <div className="text-xs text-muted-foreground">{label}</div>
    </a>
  )
}

function Section({
  id,
  icon,
  title,
  hint,
  count,
  empty,
  children,
}: {
  id: string
  icon: ReactNode
  title: string
  hint?: string
  count: number
  empty: string
  children: ReactNode
}) {
  return (
    <section id={id} className="space-y-2">
      <div className="flex items-center gap-2">
        {icon}
        <h3 className="font-medium">{title}</h3>
        <Badge variant="secondary">{count}</Badge>
      </div>
      {hint && count > 0 && <p className="text-xs text-muted-foreground">{hint}</p>}
      {count === 0 ? (
        <p className="text-sm text-muted-foreground">{empty}</p>
      ) : (
        <div className="rounded-lg border divide-y">{children}</div>
      )}
    </section>
  )
}

function WorkRow({
  w,
  onOpen,
  children,
}: {
  w: WorkItem
  onOpen: () => void
  children: ReactNode
}) {
  const Icon = tableIcon(w.type_icon)
  return (
    <button
      onClick={onOpen}
      className="w-full text-left px-3 py-2 flex items-center gap-3 hover:bg-accent/50 text-sm"
    >
      <Icon className="h-4 w-4 text-muted-foreground shrink-0" />
      <span className="font-mono">{w.item_code}</span>
      <Badge variant="outline" className="text-xs">
        Rev {w.revision}
      </Badge>
      <span className="truncate">{w.label}</span>
      <LifecycleBadge state={w.lifecycle_state} />
      <span className="ml-auto text-xs whitespace-nowrap">{children}</span>
      {w.owner?.kind === 'group' && (
        <span className="text-xs text-muted-foreground whitespace-nowrap">via {w.owner.name}</span>
      )}
    </button>
  )
}

function ApprovalRow({ p, onOpen }: { p: PendingApproval; onOpen: () => void }) {
  return (
    <button
      onClick={onOpen}
      className="w-full text-left px-3 py-2 flex items-center gap-3 hover:bg-accent/50 text-sm"
    >
      <span className="font-mono">{p.item.item_code}</span>
      <Badge variant="outline" className="text-xs">
        Rev {p.item.revision}
      </Badge>
      <span className="truncate">{p.item.label}</span>
      <span className="text-xs text-muted-foreground">{p.type_name}</span>
      <span className="ml-auto text-xs text-muted-foreground whitespace-nowrap">
        {p.step_name} · from {p.submitted_by} · {relativeTime(p.submitted_at)}
        {p.waiting_on.length > 1 && ` · also ${joinNames(p.waiting_on, 'or')}`}
      </span>
    </button>
  )
}

function DesignRow({ d, onOpen }: { d: DesignDraftSummary; onOpen: () => void }) {
  const Icon = d.target.icon ? tableIcon(d.target.icon) : LayoutDashboard
  return (
    <button
      onClick={onOpen}
      className="w-full text-left px-3 py-2 flex items-center gap-3 hover:bg-accent/50 text-sm"
    >
      <Icon className="h-4 w-4 text-muted-foreground shrink-0" />
      <span className="truncate font-medium">
        {d.target.name} {d.target.kind === 'table' ? 'table' : 'dashboard'}
      </span>
      <span className="text-xs text-muted-foreground">
        {d.changes === 1 ? '1 change' : `${d.changes} changes`}
      </span>
      <span className="ml-auto text-xs text-muted-foreground whitespace-nowrap">
        {d.step_count > 1 && `${d.step_name} · `}from {d.author}
        {d.submitted_at && ` · ${relativeTime(d.submitted_at)}`}
      </span>
    </button>
  )
}
