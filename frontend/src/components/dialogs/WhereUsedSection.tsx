import { useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { AlertTriangle, ChevronDown, ChevronRight } from 'lucide-react'
import type { InboundLinkGroup } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { cn } from '@/lib/utils'

/** "Used by 42 Assemblies": inbound links grouped by table, each group expandable to its records. */
export function WhereUsedSection({ groups }: { groups: InboundLinkGroup[] | undefined }) {
  const navigate = useNavigate()
  const [open, setOpen] = useState<Record<string, boolean>>({})

  if (!groups) return null
  if (groups.length === 0) {
    return <p className="text-sm text-muted-foreground">Not used by any other record</p>
  }

  return (
    <div className="space-y-1">
      {groups.map((group) => {
        // A record can link here through several columns; count records once
        const records = new Set(group.items.map((i) => i.source_id)).size
        const suspects = group.items.filter((i) => i.is_suspect).length
        const expanded = open[group.item_type.slug] ?? false
        return (
          <div key={group.item_type.slug} className="rounded-md border">
            <button
              className="w-full flex items-center gap-2 p-2 text-sm hover:bg-accent rounded-md"
              aria-expanded={expanded}
              onClick={() => setOpen((o) => ({ ...o, [group.item_type.slug]: !expanded }))}
            >
              {expanded ? (
                <ChevronDown className="h-4 w-4" />
              ) : (
                <ChevronRight className="h-4 w-4" />
              )}
              <span>
                Used by <span className="font-semibold tabular-nums">{records}</span>{' '}
                {group.item_type.name}
              </span>
              {suspects > 0 && (
                <Badge variant="warning" className="ml-auto gap-1 text-xs">
                  <AlertTriangle className="h-3 w-3" />
                  {suspects} suspect
                </Badge>
              )}
            </button>
            {expanded && (
              <div className="px-2 pb-2 space-y-0.5">
                {group.items.map((inbound) => (
                  <button
                    key={inbound.link_id}
                    className={cn(
                      'w-full px-2 py-1 rounded text-left text-sm hover:bg-accent flex items-center gap-2',
                      inbound.is_suspect && 'ring-1 ring-warning'
                    )}
                    onClick={() => navigate(`/t/${group.item_type.slug}?item=${inbound.source_id}`)}
                  >
                    <span className="font-mono">{inbound.source_item_code}</span>
                    <Badge variant="outline" className="text-xs">
                      {inbound.source_revision}
                    </Badge>
                    <span className="text-muted-foreground truncate flex-1">
                      {inbound.source_label}
                    </span>
                    {inbound.pinned_target_revision && (
                      <span className="text-xs text-muted-foreground shrink-0">
                        pinned to {inbound.pinned_target_revision}
                      </span>
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}
