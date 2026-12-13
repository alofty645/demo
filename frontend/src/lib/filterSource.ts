import { useMemo } from 'react'
import { getColumnValues, getSharedColumnValues } from '@/api/client'
import type { ItemTypeWithFields } from '@/api/types'
import {
  chartColumns,
  useChartColumns,
  type ChartColumn,
  type ColumnKind,
} from '@/lib/chartColumns'

type ColumnValue = { key: string | null; label: string; count: number }

/**
 * Where filter chips get their columns and values: one table's columns, or
 * every column of a shared dashboard's tables.
 */
export interface FilterSource {
  /** Query key prefix for a column's values */
  cacheKey: string[]
  columns: ChartColumn[]
  kindOf: (key: string | undefined) => ColumnKind | undefined
  nameOf: (key: string) => string
  loadValues: (column: string) => Promise<ColumnValue[]>
}

export function useTableSource(itemType: ItemTypeWithFields): FilterSource {
  const { columns, kindOf, nameOf } = useChartColumns(itemType)
  return useMemo(
    () => ({
      cacheKey: ['columnValues', itemType.slug],
      columns,
      kindOf,
      nameOf,
      loadValues: (column: string) => getColumnValues(itemType.slug, column),
    }),
    [itemType.slug, columns, kindOf, nameOf]
  )
}

/**
 * Columns for a shared dashboard's filters: every column any of its tables
 * has (own or through links), once per key. Each heading says which tables
 * a filter on it narrows; the others are left alone.
 */
export function useSharedSource(
  dashboardId: string,
  tables: ItemTypeWithFields[],
  all: ItemTypeWithFields[]
): FilterSource {
  return useMemo(() => {
    const byKey = new Map<string, { column: ChartColumn; tables: string[] }>()
    for (const t of tables) {
      for (const c of chartColumns(t, all.length ? all : tables)) {
        const seen = byKey.get(c.key)
        if (seen) {
          if (!seen.tables.includes(t.name)) seen.tables.push(t.name)
        } else byKey.set(c.key, { column: c, tables: [t.name] })
      }
    }
    const via = (names: string[]) =>
      names.length === tables.length && tables.length > 1
        ? 'Every table'
        : `Only ${names.join(', ')}`
    const columns = [...byKey.values()].map(({ column, tables: names }) => ({
      ...column,
      via: via(names),
    }))
    // Columns every table has first, then each "Only …" group together
    const groups = [...new Set(['Every table', ...columns.map((c) => c.via)])]
    const sorted = groups.flatMap((v) => columns.filter((c) => c.via === v))
    const index = new Map(sorted.map((c) => [c.key, c]))
    return {
      cacheKey: ['sharedColumnValues', dashboardId],
      columns: sorted,
      kindOf: (key: string | undefined) => (key ? index.get(key)?.kind : undefined),
      nameOf: (key: string) => index.get(key)?.name ?? key,
      loadValues: (column: string) => getSharedColumnValues(dashboardId, column),
    }
  }, [dashboardId, tables, all])
}
