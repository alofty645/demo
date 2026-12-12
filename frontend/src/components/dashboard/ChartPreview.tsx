import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { previewChart } from '@/api/client'
import type { ChartConfig, ChartKind } from '@/api/types'
import { ApiRequestError } from '@/api/client'
import { ChartBody } from './ChartBody'

/** Wait until `value` has stopped changing for `ms`. */
function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value)
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms)
    return () => clearTimeout(t)
  }, [value, ms])
  return v
}

/** A live preview of an unsaved chart, refreshed a moment after each change. */
export function ChartPreview({
  slug,
  kind,
  config,
  enabled,
}: {
  slug: string
  kind: ChartKind
  config: ChartConfig
  enabled: boolean
}) {
  const input = useDebounced(JSON.stringify({ kind, config }), 300)
  const { data, error, isFetching } = useQuery({
    queryKey: ['chartPreview', slug, input],
    queryFn: () => previewChart(slug, JSON.parse(input)),
    enabled,
    placeholderData: (prev) => prev,
    retry: false,
  })
  const message =
    error instanceof ApiRequestError
      ? ((Object.values(error.details ?? {})[0] as string | undefined) ?? error.message)
      : error
        ? (error as Error).message
        : null

  return (
    <div className="rounded-lg border bg-card p-3 min-h-32 relative">
      <div className="text-xs text-muted-foreground mb-2 flex justify-between">
        <span>Preview</span>
        {isFetching && <span>Updating…</span>}
      </div>
      {!enabled ? (
        <p className="text-sm text-muted-foreground py-6">Pick the columns to see the chart.</p>
      ) : message ? (
        <p className="text-sm text-warning py-6">{message}</p>
      ) : data ? (
        <ChartBody kind={JSON.parse(input).kind} config={data.config} data={data.data} />
      ) : (
        <p className="text-sm text-muted-foreground py-6">Counting…</p>
      )}
    </div>
  )
}
