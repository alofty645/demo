/** Cell renderers and header for the table grid (TableView). */
import { ChevronDown, ChevronRight, Eye, Lock, SlidersHorizontal } from 'lucide-react'
import type { HydratedItem, FieldDefinition } from '@/api/types'
import { formatNumber } from '@/lib/dashboard'
import { Badge } from '@/components/ui/badge'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { type Subtotal } from '@/components/grid/grouping'
import { cn, stringToColor } from '@/lib/utils'
import { isLocked, lifecycleLabel, lockReason } from '@/lib/lifecycle'
import { OpenInWindchill } from '@/components/windchill/WindchillMark'

export function InspectCellRenderer(props: {
  data: HydratedItem
  onInspect: (id: string) => void
}) {
  return (
    <button
      className="p-1 hover:bg-accent rounded"
      onClick={() => props.onInspect(props.data.id)}
      title="View details"
    >
      <Eye className="h-4 w-4" />
    </button>
  )
}

/** Lock icon for In Review/Released/Obsolete rows; click opens the record, where Revise lives. */
export function LockCellRenderer(props: { data?: HydratedItem; onInspect: (id: string) => void }) {
  const state = props.data?.lifecycle_state
  if (!props.data || !isLocked(state)) return null
  const id = props.data.id
  if (props.data.external_url) {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <button
            className="p-1 hover:bg-accent rounded text-muted-foreground"
            onClick={() => props.onInspect(id)}
            aria-label="From Windchill, read-only"
          >
            <Lock className="h-4 w-4" />
          </button>
        </TooltipTrigger>
        <TooltipContent className="max-w-xs">
          From Windchill, read-only here. Change it in Windchill.
        </TooltipContent>
      </Tooltip>
    )
  }
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          className="p-1 hover:bg-accent rounded text-muted-foreground"
          onClick={() => props.onInspect(id)}
          aria-label={lockReason(state)}
        >
          <Lock className="h-4 w-4" />
        </button>
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">
        <div>{lockReason(state)}</div>
        {state === 'Released' && (
          <div className="text-muted-foreground mt-1">
            Click to open it and use Create new revision.
          </div>
        )}
      </TooltipContent>
    </Tooltip>
  )
}

export function CodeCellRenderer(props: { value: string; data?: HydratedItem }) {
  const url = props.data?.external_url
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="font-mono text-sm">{props.value}</span>
      {url && <OpenInWindchill url={url} iconOnly />}
    </span>
  )
}

export function OwnerCellRenderer(props: { data?: HydratedItem }) {
  const owner = props.data?.owner
  if (!owner) return null
  // Records going by the table's owner (or their creator) show it muted
  const own = owner.source === 'record'
  return (
    <span
      className={cn(!own && 'text-muted-foreground')}
      title={
        own
          ? 'Owner set on this record'
          : owner.source === 'table'
            ? "The table's owner"
            : 'Created this revision (no owner set)'
      }
    >
      {owner.name}
      {owner.kind === 'group' && <span className="text-muted-foreground"> (group)</span>}
    </span>
  )
}

export function RevisionCellRenderer(props: { value: string; data?: HydratedItem }) {
  const state = props.data?.lifecycle_state
  if (state && state !== 'Draft') {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge
            variant={
              state === 'Released' ? 'success' : state === 'InReview' ? 'warning' : 'secondary'
            }
            className="gap-1"
          >
            <Lock className="h-3 w-3" />
            {props.value}
          </Badge>
        </TooltipTrigger>
        <TooltipContent>{lifecycleLabel(state)}</TooltipContent>
      </Tooltip>
    )
  }
  return <Badge variant="outline">{props.value}</Badge>
}

export function EnumCellRenderer(props: { value: string }) {
  if (!props.value) return null
  const color = stringToColor(props.value)
  return (
    <Badge style={{ backgroundColor: color, color: '#fff' }} className="border-0">
      {props.value}
    </Badge>
  )
}

export function UnitNumberCellRenderer(props: {
  value: number | { value: number; unit: string }
  unit: string
}) {
  const val = typeof props.value === 'object' ? props.value?.value : props.value
  const unit = typeof props.value === 'object' ? props.value?.unit : props.unit
  if (val == null) return null
  return (
    <span className="text-right tabular-nums">
      {val} <span className="text-muted-foreground">{unit}</span>
    </span>
  )
}

/** Column header label with a button to edit the column's rules. */
export function ColumnHeader(props: {
  displayName: string
  field: FieldDefinition
  onEditRules: (field: FieldDefinition) => void
}) {
  const { field } = props
  const c = field.config
  const hasRules = !!c.unique || c.min != null || c.max != null || !!c.pattern || !!c.allow_multiple
  const editable =
    field.data_type !== 'lookup' &&
    field.data_type !== 'formula' &&
    field.data_type !== 'boolean' &&
    field.data_type !== 'enum' &&
    field.data_type !== 'date'
  return (
    <span className="inline-flex items-center gap-1 group/header">
      <span>{props.displayName}</span>
      {field.is_required && <span className="text-destructive">*</span>}
      {editable && (
        <button
          type="button"
          className={cn(
            'p-0.5 rounded hover:bg-accent text-muted-foreground',
            !hasRules && 'opacity-0 group-hover/header:opacity-100 focus:opacity-100'
          )}
          title={hasRules ? 'Column rules (set)' : 'Column rules'}
          aria-label={`${field.name} rules`}
          onClick={(e) => {
            e.stopPropagation()
            props.onEditRules(field)
          }}
        >
          <SlidersHorizontal className={cn('h-3 w-3', hasRules && 'text-primary')} />
        </button>
      )}
    </span>
  )
}

// Group header rows

export function GroupLabelCell(props: {
  group: { key: string; label: string }
  count: number
  collapsed: boolean
  onToggle: (key: string) => void
}) {
  const { group, count, collapsed, onToggle } = props
  return (
    <button
      type="button"
      className="w-full h-full flex items-center gap-1.5 px-2 text-left font-semibold"
      title={collapsed ? 'Show this group' : 'Hide this group'}
      onClick={() => onToggle(group.key)}
    >
      {collapsed ? (
        <ChevronRight className="h-4 w-4 shrink-0" />
      ) : (
        <ChevronDown className="h-4 w-4 shrink-0" />
      )}
      <span className="truncate">{group.label}</span>
      <span className="text-xs font-normal text-muted-foreground tabular-nums">({count})</span>
    </button>
  )
}

export function SubtotalCell(props: { total: Subtotal | null; unit: string | null }) {
  if (!props.total) return null
  return (
    <span className="font-semibold tabular-nums" title="Sum of the group">
      {formatNumber(Math.round(props.total.sum * 1e6) / 1e6)}
      {props.unit ? ` ${props.unit}` : ''}
    </span>
  )
}

export function EmptyCell() {
  return null
}
