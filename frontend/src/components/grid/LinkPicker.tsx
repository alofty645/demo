import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Check, X } from 'lucide-react'
import { search } from '@/api/client'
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
  const [query, setQuery] = useState('')
  const debounced = useDebounced(query.trim(), 150)

  const { data: results = [], isFetching } = useQuery({
    queryKey: ['linkSearch', targetSlug, debounced],
    queryFn: () => search(debounced, 50, targetSlug),
    staleTime: 10_000,
  })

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

  return (
    <Command shouldFilter={false} className={cn('border rounded-md', className)}>
      {multiple && selected.length > 0 && (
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
      )}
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
