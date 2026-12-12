import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useNavigate } from 'react-router-dom'
import { LayoutDashboard, Plus } from 'lucide-react'
import { listSharedDashboards } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import { DashboardDetailsDialog } from '@/components/dashboard/SharedDashboardDialogs'
import { tableIcon } from '@/lib/tableIcons'
import { formatDate } from '@/lib/utils'

/** Every shared dashboard by name: pages of charts drawn from several tables. */
export function SharedDashboardsView() {
  const navigate = useNavigate()
  const [newOpen, setNewOpen] = useState(false)
  const { data: dashboards = [], isLoading } = useQuery({
    queryKey: ['sharedDashboards'],
    queryFn: listSharedDashboards,
  })

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 py-4 border-b flex items-center justify-between shrink-0">
        <div>
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <LayoutDashboard className="h-5 w-5" />
            Dashboards
          </h2>
          <p className="text-sm text-muted-foreground">
            Shared pages of charts from several tables, such as a programme or product overview.
            Each table also has its own Dashboard tab.
          </p>
        </div>
        <Button size="sm" onClick={() => setNewOpen(true)}>
          <Plus className="h-4 w-4 mr-1" />
          New dashboard
        </Button>
      </div>

      <ScrollArea className="flex-1">
        <div className="p-6 max-w-4xl space-y-2">
          {isLoading ? (
            <p className="text-muted-foreground animate-pulse">Loading…</p>
          ) : dashboards.length === 0 ? (
            <div className="rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground">
              No shared dashboards yet. Create one here, or use "Add to a shared dashboard" on any
              chart of a table's Dashboard tab.
            </div>
          ) : (
            dashboards.map((d) => (
              <Link
                key={d.id}
                to={`/dashboards/${d.id}`}
                className="block rounded-md border p-4 hover:bg-muted/40 transition-colors"
              >
                <div className="flex items-center gap-2 flex-wrap">
                  <span className="font-medium">{d.name}</span>
                  {d.tables.map((t) => {
                    const Icon = tableIcon(t.icon)
                    return (
                      <Badge key={t.slug} variant="secondary" className="gap-1 font-normal">
                        <Icon className="h-3 w-3" />
                        {t.name}
                      </Badge>
                    )
                  })}
                  <span className="ml-auto text-xs text-muted-foreground">
                    {d.chart_count} {d.chart_count === 1 ? 'chart' : 'charts'}
                  </span>
                </div>
                {d.description && (
                  <p className="text-sm text-muted-foreground mt-1">{d.description}</p>
                )}
                <p className="text-xs text-muted-foreground mt-1">
                  {d.created_by ? `Created by ${d.created_by} · ` : ''}changed{' '}
                  {formatDate(d.updated_at)}
                </p>
              </Link>
            ))
          )}
        </div>
      </ScrollArea>

      <DashboardDetailsDialog
        open={newOpen}
        onOpenChange={setNewOpen}
        onSaved={(d) => navigate(`/dashboards/${d.id}`)}
      />
    </div>
  )
}
