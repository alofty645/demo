import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Check, Loader2, X } from 'lucide-react'
import {
  ApiRequestError,
  listItemTypes,
  resolveWindchill,
  search,
  searchWindchill,
} from '@/api/client'
import type { WindchillHit, WindchillKind } from '@/api/types'
import { WindchillMark } from '@/components/windchill/WindchillMark'
import { WINDCHILL_NOUN, windchillKind } from '@/lib/windchill'
import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from '@/components/ui/command'
import { cn } from '@/lib/utils'

import type { PickedRecord } from '@/lib/links'

export type { PickedRecord }

function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value)
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms)
    return () => clearTimeout(t)
  }, [value, ms])
  return debounced
}

interface LinkPickerProps {
  /** Slug of the table the column links to. */
  targetSlug: string
  targetName?: string
  multiple: boolean
  selected: PickedRecord[]
  /** Single fields: called once with the chosen record (or none to clear). */
  onChange: (selected: PickedRecord[]) => void
  autoFocus?: boolean
  className?: string
}

/**
 * Searchable list of records in the linked table, showing "code · label".
 * Single fields pick one record; multi fields toggle records and show them as
 * removable chips above the list.
 */
export function LinkPicker({
  targetSlug,
  targetName,
  multiple,
  selected,
  onChange,
  autoFocus,
  className,
}: LinkPickerProps) {
  const { data: itemTypes } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const kind = windchillKind(itemTypes?.find((t) => t.slug === targetSlug))
  if (kind) {
    return (
      <WindchillPicker
        kind={kind}
        multiple={multiple}
        selected={selected}
        onChange={onChange}
        autoFocus={autoFocus}
        className={className}
      />
    )
  }
  return (
    <RecordPicker
      targetSlug={targetSlug}
      targetName={targetName}
      multiple={multiple}
      selected={selected}
      onChange={onChange}
      autoFocus={autoFocus}
      className={className}
    />
  )
}

function useToggle(
  multiple: boolean,
  selected: PickedRecord[],
  onChange: (selected: PickedRecord[]) => void
) {
  const isSelected = (id: string) => selected.some((s) => s.id === id)
  const toggle = (record: PickedRecord) => {
    if (!multiple) {
      onChange(isSelected(record.id) ? [] : [record])
      return
    }
    onChange(
      isSelected(record.id) ? selected.filter((s) => s.id !== record.id) : [...selected, record]
    )
  }
  return { isSelected, toggle }
}

function SelectedChips({
  selected,
  onChange,
}: {
  selected: PickedRecord[]
  onChange: (selected: PickedRecord[]) => void
}) {
  return (
    <div className="flex flex-wrap gap-1 p-2 border-b" data-testid="link-chips">
      {selected.map((s) => (
        <span
          key={s.id}
          className="inline-flex items-center gap-1 rounded bg-secondary px-2 py-0.5 text-xs"
        >
          <span className="font-mono">{s.item_code}</span>
          <span className="text-muted-foreground truncate max-w-[140px]">{s.label}</span>
          <button
            type="button"
            className="hover:text-destructive"
            aria-label={`Remove ${s.item_code}`}
            onClick={() => onChange(selected.filter((x) => x.id !== s.id))}
          >
            <X className="h-3 w-3" />
          </button>
        </span>
      ))}
    </div>
  )
}

/**
 * Columns that refer to Windchill search Windchill itself, live. Picking an
 * object reads it from Windchill and links its read-only record here.
 */
function WindchillPicker({
  kind,
  multiple,
  selected,
  onChange,
  autoFocus,
  className,
}: Omit<LinkPickerProps, 'targetSlug' | 'targetName'> & { kind: WindchillKind }) {
  const [query, setQuery] = useState('')
  const [picking, setPicking] = useState<string | null>(null)
  const [pickError, setPickError] = useState<string | null>(null)
  const debounced = useDebounced(query.trim(), 250)
  const { isSelected, toggle } = useToggle(multiple, selected, onChange)

  const {
    data: results = [],
    isFetching,
    error,
  } = useQuery({
    queryKey: ['windchillSearch', kind, debounced],
    queryFn: () => searchWindchill(kind, debounced, 20),
    staleTime: 10_000,
    retry: false,
  })

  const pick = async (hit: WindchillHit) => {
    setPickError(null)
    if (hit.item_id) {
      toggle({ id: hit.item_id, item_code: hit.number, label: hit.name })
      return
    }
    setPicking(hit.number)
    try {
      const resolved = await resolveWindchill(kind, hit.number)
      toggle({ id: resolved.item_id, item_code: resolved.number, label: resolved.name })
    } catch (e) {
      setPickError(e instanceof ApiRequestError ? e.message : 'Could not read it from Windchill')
    } finally {
      setPicking(null)
    }
  }

  // Keep the first hit highlighted as results arrive, so typing or pasting a
  // number and pressing Enter picks it
  const [active, setActive] = useState('')
  const firstNumber = results[0]?.number ?? ''
  useEffect(() => setActive(firstNumber), [firstNumber])

  const noun = WINDCHILL_NOUN[kind]
  const searchError =
    error instanceof ApiRequestError ? error.message : error ? String(error) : null
  return (
    <Command
      shouldFilter={false}
      value={active}
      onValueChange={setActive}
      className={cn('border rounded-md', className)}
    >
      {multiple && selected.length > 0 && <SelectedChips selected={selected} onChange={onChange} />}
      <div className="flex items-center gap-2 px-3 pt-2 text-xs text-muted-foreground">
        <WindchillMark /> Searching Windchill {noun}s live
      </div>
      <CommandInput
        autoFocus={autoFocus}
        placeholder={`Windchill ${noun} number or name...`}
        value={query}
        onValueChange={setQuery}
      />
      <CommandList className="max-h-60">
        <CommandEmpty>
          {searchError ?? (isFetching ? 'Searching Windchill...' : `No Windchill ${noun} found`)}
        </CommandEmpty>
        {!multiple && selected.length > 0 && (
          <CommandItem value="__clear" onSelect={() => onChange([])}>
            <span className="text-muted-foreground">Clear link</span>
          </CommandItem>
        )}
        {results.map((hit) => {
          const chosen = !!hit.item_id && isSelected(hit.item_id)
          return (
            <CommandItem key={hit.number} value={hit.number} onSelect={() => pick(hit)}>
              {picking === hit.number ? (
                <Loader2 className="mr-2 h-4 w-4 animate-spin" />
              ) : (
                <Check className={cn('mr-2 h-4 w-4', chosen ? 'opacity-100' : 'opacity-0')} />
              )}
              <span className="font-mono">{hit.number}</span>
              <span className="ml-2 text-muted-foreground truncate flex-1">· {hit.name}</span>
              <span className="ml-2 text-xs text-muted-foreground shrink-0">
                {hit.revision} · {hit.state}
              </span>
            </CommandItem>
          )
        })}
      </CommandList>
      {pickError && <p className="px-3 py-2 text-xs text-destructive-foreground">{pickError}</p>}
    </Command>
  )
}

function RecordPicker({
  targetSlug,
  targetName,
  multiple,
  selected,
  onChange,
  autoFocus,
  className,
}: LinkPickerProps) {
  const [query, setQuery] = useState('')
  const debounced = useDebounced(query.trim(), 150)

  const { data: results = [], isFetching } = useQuery({
    queryKey: ['linkSearch', targetSlug, debounced],
    queryFn: () => search(debounced, 50, targetSlug),
    staleTime: 10_000,
  })

  const { isSelected, toggle } = useToggle(multiple, selected, onChange)

  return (
    <Command shouldFilter={false} className={cn('border rounded-md', className)}>
      {multiple && selected.length > 0 && <SelectedChips selected={selected} onChange={onChange} />}
      <CommandInput
        autoFocus={autoFocus}
        placeholder={`Search ${targetName ?? 'records'} by ID or name...`}
        value={query}
        onValueChange={setQuery}
      />
      <CommandList className="max-h-60">
        <CommandEmpty>{isFetching ? 'Searching...' : 'No matching records'}</CommandEmpty>
        {!multiple && selected.length > 0 && (
          <CommandItem value="__clear" onSelect={() => onChange([])}>
            <span className="text-muted-foreground">Clear link</span>
          </CommandItem>
        )}
        {results.map((r) => {
          const record = { id: r.id, item_code: r.item_code, label: r.label }
          return (
            <CommandItem key={r.id} value={r.id} onSelect={() => toggle(record)}>
              <Check
                className={cn('mr-2 h-4 w-4', isSelected(r.id) ? 'opacity-100' : 'opacity-0')}
              />
              <span className="font-mono">{r.item_code}</span>
              {r.label !== r.item_code && (
                <span className="ml-2 text-muted-foreground truncate">· {r.label}</span>
              )}
            </CommandItem>
          )
        })}
      </CommandList>
    </Command>
  )
}
