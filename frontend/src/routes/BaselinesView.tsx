import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { Camera, Plus } from 'lucide-react'
import { listBaselines } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import { SaveBaselineDialog } from '@/components/dialogs/SaveBaselineDialog'
import { tableIcon } from '@/lib/tableIcons'
import { formatDate } from '@/lib/utils'

/** Every saved baseline, newest first; open one to see it or compare it with today. */
export function BaselinesView() {
  const [saveOpen, setSaveOpen] = useState(false)
  const { data: baselines = [], isLoading } = useQuery({
    queryKey: ['baselines'],
    queryFn: () => listBaselines(),
  })

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 py-4 border-b flex items-center justify-between shrink-0">
        <div>
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <Camera className="h-5 w-5" />
            Baselines
          </h2>
          <p className="text-sm text-muted-foreground">
            Named snapshots of one table or a whole product at a moment in time, such as a design
            review or a build.
          </p>
        </div>
        <Button size="sm" onClick={() => setSaveOpen(true)}>
          <Plus className="h-4 w-4 mr-1" />
          Save a baseline
        </Button>
      </div>

      <ScrollArea className="flex-1">
        <div className="p-6 max-w-4xl space-y-2">
          {isLoading ? (
            <p className="text-muted-foreground animate-pulse">Loading…</p>
          ) : baselines.length === 0 ? (
            <div className="rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground">
              No baselines yet. Save one before a design review or build, then come back to see
              everything that changed since.
            </div>
          ) : (
            baselines.map((b) => {
              return (
                <Link
                  key={b.id}
                  to={`/baselines/${b.id}`}
                  className="block rounded-md border p-4 hover:bg-muted/40 transition-colors"
                >
                  <div className="flex items-center gap-2">
                    <span className="font-medium">{b.name}</span>
                    {b.tables.map((t) => {
                      const Icon = tableIcon(t.icon)
                      return (
                        <Badge key={t.slug} variant="outline" className="text-xs gap-1">
                          <Icon className="h-3 w-3" />
                          {t.name}
                        </Badge>
                      )
                    })}
                    <span className="ml-auto text-sm text-muted-foreground">
                      {b.record_count} record{b.record_count === 1 ? '' : 's'}
                      {b.scope === 'selection' && ' (picked)'}
                    </span>
                  </div>
                  {b.description && (
                    <p className="text-sm text-muted-foreground mt-1">{b.description}</p>
                  )}
                  <p className="text-xs text-muted-foreground mt-1">
                    Saved by {b.created_by} · {formatDate(b.created_at)}
                  </p>
                </Link>
              )
            })
          )}
        </div>
      </ScrollArea>

      <SaveBaselineDialog open={saveOpen} onOpenChange={setSaveOpen} />
    </div>
  )
}
