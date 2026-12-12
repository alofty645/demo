import { useMemo } from 'react'
import { useQuery } from '@tanstack/react-query'
import { listItemTypes } from '@/api/client'
import type { ItemTypeWithFields } from '@/api/types'
import { LIFECYCLE_KEY } from '@/lib/dashboard'

/** What a chart can do with a column. */
export type ColumnKind = 'group' | 'number' | 'date'

/**
 * A column a chart can use: one of the table's own, or one reached through
 * link columns (`supplier.country` reads each linked supplier's country).
 */
export interface ChartColumn {
  key: string
  /** "Supplier › Country" */
  name: string
  kind: ColumnKind
  /** Group heading in pickers: "This table" or "Through Supplier" */
  via: string
}

const MAX_HOPS = 2
const NUMBER_TYPES = ['number', 'unit_number', 'formula']

/** The kind of a field, following lookups to the column they read. */
function kindOf(
  table: ItemTypeWithFields,
  key: string,
  all: ItemTypeWithFields[],
  depth = 0
): ColumnKind | null {
  if (key === LIFECYCLE_KEY) return 'group'
  const f = table.fields.find((x) => x.key === key)
  if (!f) return null
  if (NUMBER_TYPES.includes(f.data_type)) return 'number'
  if (f.data_type === 'date') return 'date'
  if (f.data_type === 'lookup') {
    const link = table.fields.find((x) => x.key === f.config.link_field_key)
    const target = all.find((t) => t.id === link?.config.target_item_type_id)
    return target && f.config.target_field_key && depth < 4
      ? kindOf(target, f.config.target_field_key, all, depth + 1)
      : null
  }
  return 'group'
}

/** Every column a chart on `itemType` can use, own columns first, then through each link. */
export function chartColumns(
  itemType: ItemTypeWithFields,
  all: ItemTypeWithFields[]
): ChartColumn[] {
  const out: ChartColumn[] = []
  const walk = (
    table: ItemTypeWithFields,
    prefix: string,
    namePrefix: string,
    via: string,
    hops: number
  ) => {
    out.push({
      key: `${prefix}${LIFECYCLE_KEY}`,
      name: `${namePrefix}Lifecycle state`,
      kind: 'group',
      via,
    })
    for (const f of table.fields) {
      const kind = kindOf(table, f.key, all)
      if (kind) out.push({ key: prefix + f.key, name: namePrefix + f.name, kind, via })
    }
    if (hops >= MAX_HOPS) return
    for (const f of table.fields) {
      if (f.data_type !== 'record_link') continue
      const target = all.find((t) => t.id === f.config.target_item_type_id)
      if (!target) continue
      walk(
        target,
        `${prefix}${f.key}.`,
        `${namePrefix}${f.name} › `,
        `Through ${namePrefix}${f.name}`,
        hops + 1
      )
    }
  }
  walk(itemType, '', '', 'This table', 0)
  return out
}

/** Chart columns for a table, with a name lookup. Falls back to own columns while loading. */
export function useChartColumns(itemType: ItemTypeWithFields) {
  const { data: all } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  return useMemo(() => {
    const columns = chartColumns(itemType, all ?? [itemType])
    const byKey = new Map(columns.map((c) => [c.key, c]))
    return {
      columns,
      groupable: columns.filter((c) => c.kind === 'group' || c.kind === 'date'),
      numbers: columns.filter((c) => c.kind === 'number'),
      dates: columns.filter((c) => c.kind === 'date'),
      kindOf: (key: string | undefined) => (key ? byKey.get(key)?.kind : undefined),
      nameOf: (key: string) => byKey.get(key)?.name ?? key,
    }
  }, [itemType, all])
}

export type ChartColumns = ReturnType<typeof useChartColumns>
