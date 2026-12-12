import type { LifecycleState } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { lifecycleLabel } from '@/lib/lifecycle'
import { cn } from '@/lib/utils'

export function LifecycleBadge({
  state,
  className,
}: {
  state: LifecycleState
  className?: string
}) {
  const variant =
    state === 'Released'
      ? 'success'
      : state === 'Obsolete'
        ? 'secondary'
        : state === 'InReview'
          ? 'warning'
          : 'info'
  return (
    <Badge variant={variant} className={cn('text-xs', className)}>
      {lifecycleLabel(state)}
    </Badge>
  )
}
