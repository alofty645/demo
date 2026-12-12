import { useMemo } from 'react'
import { useSearchParams } from 'react-router-dom'
import type { ChartFilter } from '@/api/types'

/** Dashboard filters live in the URL (`?filters=`), so a filtered view can be shared as a link. */
export function useDashboardFilters() {
  const [searchParams, setSearchParams] = useSearchParams()
  const raw = searchParams.get('filters')
  const filters = useMemo<ChartFilter[]>(() => {
    try {
      const parsed = raw ? JSON.parse(raw) : []
      return Array.isArray(parsed) ? parsed : []
    } catch {
      return []
    }
  }, [raw])
  const setFilters = (next: ChartFilter[]) =>
    setSearchParams(
      (prev) => {
        const p = new URLSearchParams(prev)
        if (next.length) p.set('filters', JSON.stringify(next))
        else p.delete('filters')
        return p
      },
      { replace: true }
    )
  return [filters, setFilters] as const
}
