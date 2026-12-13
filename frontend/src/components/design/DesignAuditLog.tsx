import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { listDesignAudit } from '@/api/client'
import type { DesignAuditRow } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { relativeTime } from '@/lib/editConflict'
import { formatDate } from '@/lib/utils'

const ELEMENT: Record<string, string> = {
  field: 'Column',
  format_rules: 'Formatting',
  owner: 'Owner',
  flow: 'Approval flow',
  chart: 'Chart',
  note: 'Commentary',
  order: 'Layout',
  name: 'Name',
  description: 'Description',
  dashboard: 'Dashboard',
}

const ACTION: Record<string, { label: string; variant: 'default' | 'secondary' | 'destructive' }> =
  {
    add: { label: 'Added', variant: 'default' },
    change: { label: 'Changed', variant: 'secondary' },
    remove: { label: 'Removed', variant: 'destructive' },
  }

const TARGET: Record<string, string> = {
  table: 'table design',
  table_dashboard: 'dashboard tab',
  dashboard: 'dashboard',
}

/** A line in words for the change, where the audit row carries one. */
function detail(r: DesignAuditRow): string | null {
  const side = (r.after ?? r.before) as Record<string, unknown> | null
  if (!side || typeof side !== 'object') return null
  if (typeof side.summary === 'string') return side.summary
  if (typeof side.name === 'string' && r.element === 'owner') return String(side.name)
  if (typeof side.title === 'string') return String(side.title)
  return null
}

/**
 * Published design changes (table columns, rules, formatting, owner and
 * flow; dashboard charts and commentary), newest first: who proposed each
 * and who approved it.
 */
export function DesignAuditLog({ typeSlug }: { typeSlug?: string | null }) {
  const {
    data = [],
    isLoading,
    isError,
    error,
  } = useQuery({
    queryKey: ['designAudit', typeSlug ?? null],
    queryFn: () => listDesignAudit({ item_type: typeSlug ?? undefined, limit: 500 }),
  })
  return (
    <ScrollArea className="flex-1">
      <table className="w-full text-sm">
        <thead className="sticky top-0 bg-card border-b text-left text-xs text-muted-foreground">
          <tr>
            <th className="px-4 py-2 font-medium w-36">Published</th>
            <th className="px-4 py-2 font-medium w-40">Proposed by</th>
            <th className="px-4 py-2 font-medium w-40">Approved by</th>
            <th className="px-4 py-2 font-medium w-56">Where</th>
            <th className="px-4 py-2 font-medium">Change</th>
          </tr>
        </thead>
        <tbody>
          {data.map((r) => {
            const action = ACTION[r.action] ?? ACTION.change
            const where =
              r.target_kind === 'dashboard' && r.dashboard_id
                ? `/dashboards/${r.dashboard_id}`
                : r.type_slug
                  ? r.target_kind === 'table'
                    ? `/t/${r.type_slug}?view=table`
                    : `/t/${r.type_slug}`
                  : null
            const line = detail(r)
            return (
              <tr key={r.id} className="border-b align-top">
                <td className="px-4 py-2 whitespace-nowrap">
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <span>{relativeTime(r.published_at)}</span>
                    </TooltipTrigger>
                    <TooltipContent>{formatDate(r.published_at)}</TooltipContent>
                  </Tooltip>
                </td>
                <td className="px-4 py-2 whitespace-nowrap">{r.proposed_by}</td>
                <td className="px-4 py-2 whitespace-nowrap">{r.approved_by}</td>
                <td className="px-4 py-2">
                  {where ? (
                    <Link to={where} className="hover:underline">
                      {r.target_name}
                    </Link>
                  ) : (
                    r.target_name
                  )}
                  <div className="text-xs text-muted-foreground">{TARGET[r.target_kind]}</div>
                </td>
                <td className="px-4 py-2">
                  <div className="flex items-center gap-2 flex-wrap">
                    <Badge variant={action.variant} className="text-xs">
                      {action.label}
                    </Badge>
                    {(ELEMENT[r.element] ?? r.element) !== r.element_name && (
                      <span className="text-muted-foreground">
                        {ELEMENT[r.element] ?? r.element}
                      </span>
                    )}
                    <span className="font-medium">{r.element_name}</span>
                    {r.draft_id && (
                      <Link
                        to={`/design-reviews/${r.draft_id}`}
                        className="text-xs text-muted-foreground hover:text-foreground underline"
                      >
                        review
                      </Link>
                    )}
                  </div>
                  {line && <div className="text-xs text-muted-foreground mt-0.5">{line}</div>}
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
      {isLoading && <p className="p-6 text-center text-muted-foreground">Loading…</p>}
      {isError && <p className="p-6 text-center text-destructive">{(error as Error).message}</p>}
      {!isLoading && !isError && data.length === 0 && (
        <p className="p-6 text-center text-muted-foreground">No design changes published yet.</p>
      )}
    </ScrollArea>
  )
}
