import { AlertTriangle, Link } from 'lucide-react'
import type { HydratedItem, HydratedLink } from '@/api/types'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import { linkList, linkText } from '@/lib/links'

/** Link cells: one chip per linked record; suspect links get the warning ring. */
export function LinkCellRenderer(props: { data?: HydratedItem; fieldKey: string }) {
  const links = linkList(props.data?.links?.[props.fieldKey])
  if (links.length === 0) return <span className="text-muted-foreground italic">-</span>
  return (
    <div className="flex h-full items-center gap-1 overflow-hidden">
      {links.map((link) => (
        <LinkChip key={link.link_id} link={link} />
      ))}
    </div>
  )
}

function LinkChip({ link }: { link: HydratedLink }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div
          className={cn(
            'inline-flex items-center gap-1 px-2 py-0.5 rounded text-sm cursor-pointer shrink-0',
            'bg-secondary/60 hover:bg-secondary/80',
            link.is_suspect && 'ring-2 ring-warning'
          )}
        >
          <Link className="h-3 w-3 text-muted-foreground" />
          {link.is_suspect && <AlertTriangle className="h-3 w-3 text-warning" />}
          <span className="truncate max-w-[200px]">{linkText(link)}</span>
        </div>
      </TooltipTrigger>
      <TooltipContent>
        <div className="text-xs">
          <div>
            {link.target_item_code} Rev {link.target_revision}
          </div>
          {link.is_suspect && (
            <div className="text-warning mt-1">Suspect link - review required</div>
          )}
          {link.pinned_target_revision && (
            <div className="text-muted-foreground mt-1">
              Pinned to Rev {link.pinned_target_revision}
            </div>
          )}
        </div>
      </TooltipContent>
    </Tooltip>
  )
}
