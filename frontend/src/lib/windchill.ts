import { useQuery } from '@tanstack/react-query'
import { getWindchillStatus } from '@/api/client'
import type { ItemType, WindchillChange, WindchillKind } from '@/api/types'

/** The Windchill object kind a table mirrors, or null for the team's own tables. */
export function windchillKind(itemType?: Pick<ItemType, 'is_external' | 'external_source'>) {
  if (!itemType?.is_external || !itemType.external_source?.startsWith('windchill:')) return null
  return itemType.external_source.slice('windchill:'.length) as WindchillKind
}

export const WINDCHILL_NOUN: Record<WindchillKind, string> = {
  part: 'part',
  document: 'document',
  change_notice: 'change notice',
}

/** Windchill values a reference column can show beside it (keys of the Windchill table). */
export const WINDCHILL_VALUES: { key: string; label: string; kinds: WindchillKind[] }[] = [
  { key: 'wc_revision', label: 'Revision', kinds: ['part', 'document', 'change_notice'] },
  { key: 'state', label: 'State', kinds: ['part', 'document', 'change_notice'] },
  { key: 'change_notice', label: 'Latest change notice', kinds: ['part', 'document'] },
  { key: 'wc_modified_by', label: 'Modified by', kinds: ['part', 'document', 'change_notice'] },
  { key: 'wc_modified', label: 'Last modified', kinds: ['part', 'document', 'change_notice'] },
]

const VALUE_LABEL: Record<string, string> = { wc_revision: 'revision', state: 'state' }

/** "revision A.3 → B.1, state Released → In Work" */
export function describeWindchillChange(change: WindchillChange): string {
  return Object.entries(change.changes)
    .map(([key, { from, to }]) => `${VALUE_LABEL[key] ?? key} ${from ?? 'none'} → ${to ?? 'none'}`)
    .join(', ')
}

/** Windchill connection and sync status; polls while a sync is running. */
export function useWindchillStatus() {
  return useQuery({
    queryKey: ['windchillStatus'],
    queryFn: getWindchillStatus,
    staleTime: 30_000,
    refetchInterval: (query) => (query.state.data?.running ? 1500 : 60_000),
  })
}

/** "3 min ago" style for sync times. */
export function timeAgo(iso: string): string {
  const seconds = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000)
  if (seconds < 60) return 'just now'
  const minutes = Math.round(seconds / 60)
  if (minutes < 60) return `${minutes} min ago`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} h ago`
  return new Date(iso).toLocaleDateString()
}
