import { useEffect, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Filter, Plus, X } from 'lucide-react'
import type { ChartFilter, ItemTypeWithFields } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { cn } from '@/lib/utils'
import { SelectGroup, SelectLabel } from '@/components/ui/select'
import { describeFilter } from '@/lib/dashboard'
import type { ChartColumn } from '@/lib/chartColumns'
import { useTableSource, type FilterSource } from '@/lib/filterSource'

/** Column options grouped under "This table" / "Through <link>" headings. */
export function ColumnOptions({ columns }: { columns: ChartColumn[] }) {
  const groups: [string, ChartColumn[]][] = []
  for (const c of columns) {
    const last = groups[groups.length - 1]
    if (last && last[0] === c.via) last[1].push(c)
    else groups.push([c.via, [c]])
  }
  return (
    <>
      {groups.map(([via, cols]) => (
        <SelectGroup key={via}>
          {groups.length > 1 && (
            <SelectLabel className="text-xs text-muted-foreground">{via}</SelectLabel>
          )}
          {cols.map((c) => (
            <SelectItem key={c.key} value={c.key}>
              {c.name}
            </SelectItem>
          ))}
        </SelectGroup>
      ))}
    </>
  )
}

/**
 * A row of filter chips with an "Add filter" button. Each chip can be edited
 * or removed. Used for dashboard filters and for one chart's own filters.
 */
export function FilterChips({
  itemType,
  ...rest
}: {
  itemType: ItemTypeWithFields
  filters: ChartFilter[]
  onChange: (filters: ChartFilter[]) => void
  addLabel?: string
  className?: string
}) {
  const source = useTableSource(itemType)
  return <SourceFilterChips source={source} {...rest} />
}

/** Filter chips over any [`FilterSource`]: a shared dashboard's columns, for one. */
export function SourceFilterChips({
  source,
  filters,
  onChange,
  addLabel = 'Filter',
  className,
}: {
  source: FilterSource
  filters: ChartFilter[]
  onChange: (filters: ChartFilter[]) => void
  addLabel?: string
  className?: string
}) {
  const [editing, setEditing] = useState<number | 'new' | null>(null)
  const { nameOf } = source
  return (
    <div className={cn('flex flex-wrap items-center gap-2', className)}>
      {filters.map((f, i) => (
        <FilterPopover
          key={`${f.column}-${i}`}
          source={source}
          filter={f}
          open={editing === i}
          onOpenChange={(o) => setEditing(o ? i : null)}
          onApply={(nf) => onChange(filters.map((x, j) => (j === i ? nf : x)))}
        >
          <span className="inline-flex items-center rounded-full border bg-accent/60 text-xs">
            <button
              type="button"
              className="pl-3 pr-1 py-1 hover:underline"
              onClick={() => setEditing(i)}
            >
              <ChipText source={source} filter={f} />
            </button>
            <button
              type="button"
              aria-label={`Remove filter ${describeFilter(nameOf, f)}`}
              className="pr-2 pl-1 py-1 text-muted-foreground hover:text-foreground"
              onClick={(e) => {
                e.stopPropagation()
                onChange(filters.filter((_, j) => j !== i))
              }}
            >
              <X className="h-3 w-3" />
            </button>
          </span>
        </FilterPopover>
      ))}
      <FilterPopover
        source={source}
        open={editing === 'new'}
        onOpenChange={(o) => setEditing(o ? 'new' : null)}
        onApply={(nf) => onChange([...filters, nf])}
      >
        <Button type="button" variant="outline" size="sm" className="h-7 rounded-full text-xs">
          {filters.length ? <Plus className="h-3 w-3 mr-1" /> : <Filter className="h-3 w-3 mr-1" />}
          {addLabel}
        </Button>
      </FilterPopover>
      {filters.length > 1 && (
        <button
          type="button"
          className="text-xs text-muted-foreground hover:text-foreground underline"
          onClick={() => onChange([])}
        >
          Clear all
        </button>
      )}
    </div>
  )
}

/** Chip text, with link/choice keys shown by their labels where the values list has them. */
function ChipText({ source, filter }: { source: FilterSource; filter: ChartFilter }) {
  const { kindOf, nameOf } = source
  const isDate = kindOf(filter.column) === 'date'
  const { data } = useQuery({
    queryKey: [...source.cacheKey, filter.column],
    queryFn: () => source.loadValues(filter.column),
    enabled: !!filter.values && !isDate,
    staleTime: 60_000,
  })
  const labels = useMemo(
    () =>
      Object.fromEntries((data ?? []).filter((v) => v.key !== null).map((v) => [v.key, v.label])),
    [data]
  )
  return <>{describeFilter(nameOf, filter, labels)}</>
}

function FilterPopover({
  source,
  filter,
  open,
  onOpenChange,
  onApply,
  children,
}: {
  source: FilterSource
  filter?: ChartFilter
  open: boolean
  onOpenChange: (open: boolean) => void
  onApply: (f: ChartFilter) => void
  children: React.ReactNode
}) {
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align="start" className="w-72 p-3">
        {open && (
          <FilterForm
            source={source}
            initial={filter}
            onApply={(f) => {
              onApply(f)
              onOpenChange(false)
            }}
          />
        )}
      </PopoverContent>
    </Popover>
  )
}

function FilterForm({
  source,
  initial,
  onApply,
}: {
  source: FilterSource
  initial?: ChartFilter
  onApply: (f: ChartFilter) => void
}) {
  const { columns, kindOf } = source
  const [column, setColumn] = useState(initial?.column ?? '')
  const [picked, setPicked] = useState<(string | null)[]>(initial?.values ?? [])
  const [min, setMin] = useState(initial?.min !== undefined ? String(initial.min) : '')
  const [max, setMax] = useState(initial?.max !== undefined ? String(initial.max) : '')
  const [search, setSearch] = useState('')
  const isDate = kindOf(column) === 'date'
  const isNumber = kindOf(column) === 'number'
  const ranged = isDate || isNumber

  useEffect(() => {
    if (column === initial?.column) return
    setPicked([])
    setMin('')
    setMax('')
    setSearch('')
  }, [column, initial?.column])

  const { data: values, isLoading } = useQuery({
    queryKey: [...source.cacheKey, column],
    queryFn: () => source.loadValues(column),
    enabled: !!column && !ranged,
  })
  const shown = (values ?? []).filter((v) => v.label.toLowerCase().includes(search.toLowerCase()))

  const apply = () => {
    if (ranged) {
      const parse = (s: string) => (isNumber ? Number(s) : s)
      onApply({
        column,
        ...(min !== '' ? { min: parse(min) } : {}),
        ...(max !== '' ? { max: parse(max) } : {}),
      })
    } else {
      onApply({ column, values: picked })
    }
  }
  const valid = ranged
    ? (min !== '' || max !== '') &&
      (!isNumber || [min, max].every((s) => s === '' || !Number.isNaN(Number(s))))
    : picked.length > 0

  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault()
        if (valid) apply()
      }}
    >
      <div className="space-y-1.5">
        <Label className="text-xs">Column</Label>
        <Select value={column} onValueChange={setColumn}>
          <SelectTrigger className="h-8">
            <SelectValue placeholder="Pick a column" />
          </SelectTrigger>
          <SelectContent>
            <ColumnOptions columns={columns} />
          </SelectContent>
        </Select>
      </div>

      {column && ranged && (
        <div className="grid grid-cols-2 gap-2">
          <div className="space-y-1">
            <Label className="text-xs" htmlFor="filter-min">
              {isDate ? 'From' : 'At least'}
            </Label>
            <Input
              id="filter-min"
              className="h-8"
              type={isDate ? 'date' : 'number'}
              step="any"
              value={min}
              onChange={(e) => setMin(e.target.value)}
            />
          </div>
          <div className="space-y-1">
            <Label className="text-xs" htmlFor="filter-max">
              {isDate ? 'To' : 'At most'}
            </Label>
            <Input
              id="filter-max"
              className="h-8"
              type={isDate ? 'date' : 'number'}
              step="any"
              value={max}
              onChange={(e) => setMax(e.target.value)}
            />
          </div>
        </div>
      )}

      {column && !ranged && (
        <div className="space-y-1.5">
          {(values?.length ?? 0) > 8 && (
            <Input
              className="h-8"
              placeholder="Search values"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          )}
          <div className="max-h-52 overflow-auto -mx-1">
            {isLoading && <p className="text-xs text-muted-foreground px-1">Loading values…</p>}
            {shown.map((v) => {
              const on = picked.includes(v.key)
              return (
                <label
                  key={v.key ?? '__blank__'}
                  className="flex items-center gap-2 px-1 py-1 rounded hover:bg-accent text-sm cursor-pointer"
                >
                  <input
                    type="checkbox"
                    className="accent-foreground"
                    checked={on}
                    onChange={() =>
                      setPicked((p) => (on ? p.filter((k) => k !== v.key) : [...p, v.key]))
                    }
                  />
                  <span
                    className={cn('flex-1 truncate', v.key === null && 'text-muted-foreground')}
                  >
                    {v.label}
                  </span>
                  <span className="text-xs text-muted-foreground tabular-nums">{v.count}</span>
                </label>
              )
            })}
          </div>
        </div>
      )}

      <div className="flex justify-end">
        <Button type="submit" size="sm" disabled={!valid}>
          Apply
        </Button>
      </div>
    </form>
  )
}
