import type { RangeStats } from './cellRange'

interface StatusBarProps {
  shown: number
  total: number
  /** Stats of the selected block; null when one cell or nothing is selected */
  stats: RangeStats | null
}

const fmt = new Intl.NumberFormat(undefined, { maximumFractionDigits: 4 })

/** The strip under the grid: records shown, and count/sum/average of a selection, as in Excel. */
export function StatusBar({ shown, total, stats }: StatusBarProps) {
  const unit = stats?.unit ? ` ${stats.unit}` : ''
  return (
    <div
      className="h-8 px-4 border-t flex items-center gap-4 text-xs text-muted-foreground shrink-0 tabular-nums"
      data-testid="grid-status-bar"
    >
      <span>
        {shown === total
          ? `${total} record${total === 1 ? '' : 's'}`
          : `${shown} of ${total} records shown`}
      </span>
      {stats && (
        <div className="ml-auto flex items-center gap-4">
          <span>{stats.cells} cells selected</span>
          <Stat label="Count" value={fmt.format(stats.count)} />
          {stats.numeric > 0 && (
            <>
              <Stat label="Sum" value={fmt.format(stats.sum) + unit} />
              <Stat label="Average" value={fmt.format(stats.sum / stats.numeric) + unit} />
              <Stat label="Min" value={fmt.format(stats.min) + unit} />
              <Stat label="Max" value={fmt.format(stats.max) + unit} />
            </>
          )}
        </div>
      )}
    </div>
  )
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <span>
      {label}: <span className="text-foreground font-medium">{value}</span>
    </span>
  )
}
