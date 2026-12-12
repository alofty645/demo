import { AlertTriangle, Link } from 'lucide-react'
import type { HydratedItem, HydratedLink } from '@/api/types'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { OpenInWindchill, WindchillMark } from '@/components/windchill/WindchillMark'
import { cn } from '@/lib/utils'
import { linkList, linkText } from '@/lib/links'
import { describeWindchillChange } from '@/lib/windchill'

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
  // Windchill references show the number, a WC tag and a link to Windchill
  const windchill = !!link.target_external_url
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
          {windchill ? <WindchillMark /> : <Link className="h-3 w-3 text-muted-foreground" />}
          {link.is_suspect && <AlertTriangle className="h-3 w-3 text-warning" />}
          {windchill && <span className="font-mono text-xs">{link.target_item_code}</span>}
          <span className="truncate max-w-[200px]">{linkText(link)}</span>
          {windchill && link.target_external_url && (
            <OpenInWindchill url={link.target_external_url} iconOnly />
          )}
        </div>
      </TooltipTrigger>
      <TooltipContent>
        <div className="text-xs max-w-[280px]">
          <div>
            {windchill
              ? `Windchill ${link.target_item_code} · read-only, synced from Windchill`
              : `${link.target_item_code} Rev ${link.target_revision}`}
          </div>
          {link.is_suspect && link.windchill_change && (
            <div className="text-warning mt-1">
              Changed in Windchill: {describeWindchillChange(link.windchill_change)}. Review it,
              then clear the suspect flag.
            </div>
          )}
          {link.is_suspect && !link.windchill_change && (
            <div className="text-warning mt-1">Suspect link - review required</div>
          )}
          {!windchill && link.pinned_target_revision && (
            <div className="text-muted-foreground mt-1">
              Pinned to Rev {link.pinned_target_revision}
            </div>
          )}
        </div>
      </TooltipContent>
    </Tooltip>
  )
}
