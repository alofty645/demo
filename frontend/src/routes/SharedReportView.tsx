import { useMemo } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { toast } from 'sonner'
import { ArrowLeft, FileDown, FileText, Trash2 } from 'lucide-react'
import { deleteReportSnapshot, getReportSnapshot, listItemTypes } from '@/api/client'
import type { SharedChartWithData } from '@/api/types'
import { Button } from '@/components/ui/button'
import { ChartCard } from '@/components/dashboard/DashboardView'
import { useSharedSource } from '@/lib/filterSource'
import { describeFilter } from '@/lib/dashboard'
import { printToPdf, skippedNote } from '@/lib/sharedDashboard'

const noop = () => {}

/** A kept report: a shared dashboard exactly as it was when the report was taken. */
export function SharedReportView() {
  const { id = '', snapshotId = '' } = useParams()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['reportSnapshot', snapshotId],
    queryFn: () => getReportSnapshot(snapshotId),
    staleTime: Infinity,
  })
  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const typeBySlug = useMemo(() => new Map(itemTypes.map((t) => [t.slug, t])), [itemTypes])
  const tables = useMemo(
    () =>
      (data?.content.tables ?? []).flatMap((t) => {
        const found = typeBySlug.get(t.slug)
        return found ? [found] : []
      }),
    [data?.content.tables, typeBySlug]
  )
  const { nameOf } = useSharedSource(id, tables, itemTypes)

  const remove = useMutation({
    mutationFn: () => deleteReportSnapshot(snapshotId),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['reportSnapshots', id] })
      toast.success('Kept report deleted')
      navigate(`/dashboards/${id}`)
    },
    onError: (e: Error) => toast.error(e.message),
  })

  if (isLoading) return <div className="p-6 animate-pulse text-muted-foreground">Opening…</div>
  if (isError || !data) {
    return (
      <div className="p-6 space-y-2">
        <p className="text-destructive">Couldn't open the report: {(error as Error)?.message}</p>
        <Link to={`/dashboards/${id}`} className="text-sm underline">
          Back to the dashboard
        </Link>
      </div>
    )
  }

  const taken = new Date(data.created_at).toLocaleString(undefined, {
    dateStyle: 'full',
    timeStyle: 'short',
  })
  const charts = data.content.charts
  const card = (chart: SharedChartWithData, i: number) => {
    const itemType = typeBySlug.get(chart.type_slug)
    if (!itemType) return null
    return (
      <ChartCard
        key={chart.id}
        chart={chart}
        itemType={itemType}
        tableName={chart.kind === 'note' ? undefined : chart.type_name}
        isFirst={i === 0}
        isLast={i === charts.length - 1}
        onEdit={noop}
        onDelete={noop}
        onMove={noop}
        dashboardFilters={chart.filters}
        note={skippedNote(chart, nameOf)}
        readOnly
      />
    )
  }

  return (
    <div className="h-full overflow-auto print:h-auto print:overflow-visible">
      <div className="px-6 py-4 border-b flex items-start justify-between gap-4">
        <div className="min-w-0">
          <Link
            to={`/dashboards/${id}`}
            className="text-xs text-muted-foreground hover:text-foreground inline-flex items-center gap-1 print:hidden"
          >
            <ArrowLeft className="h-3 w-3" />
            Live dashboard
          </Link>
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <FileText className="h-5 w-5 shrink-0" />
            <span className="truncate">{data.title}</span>
          </h2>
          <p className="text-sm text-muted-foreground">
            As of {taken}
            {data.schedule_name ? ` · ${data.schedule_name}` : ' · Kept by hand'}
            {data.created_by && ` · ${data.created_by}`}
          </p>
          {data.filters.length > 0 && (
            <p className="text-xs text-muted-foreground">
              Filters: {data.filters.map((f) => describeFilter(nameOf, f)).join(' · ')}
            </p>
          )}
          {data.delivery_note && (
            <p className="text-xs text-muted-foreground print:hidden">{data.delivery_note}</p>
          )}
        </div>
        <div className="flex items-center gap-2 shrink-0 print:hidden">
          <Button
            size="sm"
            variant="outline"
            onClick={() =>
              printToPdf(`${data.title} ${new Date(data.created_at).toISOString().slice(0, 10)}`)
            }
          >
            <FileDown className="h-4 w-4 mr-1" />
            Save as PDF
          </Button>
          <Button
            size="sm"
            variant="ghost"
            aria-label="Delete kept report"
            onClick={() => {
              if (window.confirm('Delete this kept report?')) remove.mutate()
            }}
          >
            <Trash2 className="h-4 w-4" />
          </Button>
        </div>
      </div>
      <div className="mx-6 mt-3 rounded-md border border-dashed px-3 py-2 text-xs text-muted-foreground print:hidden">
        This is a kept copy: its numbers stay as they were when it was taken. Open the live
        dashboard for today's numbers.
      </div>
      <div className="p-4 space-y-4">
        {charts.some((c) => c.kind === 'kpi') && (
          <div className="grid gap-4 grid-cols-2 lg:grid-cols-4 print:grid-cols-4">
            {charts.map((chart, i) => chart.kind === 'kpi' && card(chart, i))}
          </div>
        )}
        <div className="grid gap-4 lg:grid-cols-2 print:grid-cols-2">
          {charts.map((chart, i) => chart.kind !== 'kpi' && card(chart, i))}
        </div>
      </div>
    </div>
  )
}
