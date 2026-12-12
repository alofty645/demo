import { ExternalLink } from 'lucide-react'
import { cn } from '@/lib/utils'

/** The small "WC" tag on anything that comes from Windchill. */
export function WindchillMark({ className }: { className?: string }) {
  return (
    <span
      className={cn(
        'inline-flex items-center rounded border border-info/50 px-1 text-[10px] font-semibold leading-4 text-info',
        className
      )}
      title="From Windchill (read-only)"
      aria-label="From Windchill"
    >
      WC
    </span>
  )
}

/** Opens the object's page in Windchill in a new tab. */
export function OpenInWindchill({
  url,
  label = 'Open in Windchill',
  iconOnly,
  className,
}: {
  url: string
  label?: string
  iconOnly?: boolean
  className?: string
}) {
  return (
    <a
      href={url}
      target="_blank"
      rel="noopener noreferrer"
      className={cn('inline-flex items-center gap-1 text-info hover:underline', className)}
      onClick={(e) => e.stopPropagation()}
      title={label}
      aria-label={label}
    >
      <ExternalLink className="h-3 w-3" />
      {!iconOnly && <span>{label}</span>}
    </a>
  )
}
