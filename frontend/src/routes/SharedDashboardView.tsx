import { useMemo, useState } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { toast } from 'sonner'
import {
  ArrowLeft,
  BarChart3,
  CalendarClock,
  FileDown,
  LayoutDashboard,
  MessageSquareText,
  Pencil,
  Plus,
  Trash2,
  UserCheck,
} from 'lucide-react'
import {
  addSharedChart,
  deleteSharedChart,
  deleteSharedDashboard,
  getSharedDashboard,
  listItemTypes,
  openSharedDashboardDraft,
  reorderSharedCharts,
  updateSharedChart,
} from '@/api/client'
import type { ItemTypeWithFields, SharedChartWithData } from '@/api/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { ChartCard } from '@/components/dashboard/DashboardView'
import { useDashboardFilters } from '@/lib/dashboardFilters'
import { SourceFilterChips } from '@/components/dashboard/Filters'
import { useSharedSource } from '@/lib/filterSource'
import { ReportsDialog } from '@/components/dashboard/ReportsDialog'
import { ChartDialog } from '@/components/dashboard/ChartDialog'
import { NoteDialog } from '@/components/dashboard/NoteDialog'
import { DashboardApproversDialog } from '@/components/design/DashboardApproversDialog'
import { DraftBar } from '@/components/design/DraftBar'
import { useDraftParam } from '@/lib/draftParam'
import { DashboardDetailsDialog } from '@/components/dashboard/SharedDashboardDialogs'
import { tableIcon } from '@/lib/tableIcons'
import { describeFilter } from '@/lib/dashboard'
import { printToPdf, skippedNote } from '@/lib/sharedDashboard'

/** A shared dashboard: charts from several tables on one page. */
export function SharedDashboardView() {
  const { id = '' } = useParams()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [renaming, setRenaming] = useState(false)
  const [pickTable, setPickTable] = useState(false)
  const [builder, setBuilder] = useState<{
    itemType: ItemTypeWithFields
    chart: SharedChartWithData | null
  } | null>(null)

  const [noteEditor, setNoteEditor] = useState<{
    host: string
    chart: SharedChartWithData | null
  } | null>(null)
  const [reportsOpen, setReportsOpen] = useState(false)
  const [filters, setFilters] = useDashboardFilters()
  const [draft, setDraft] = useDraftParam()
  const [approversOpen, setApproversOpen] = useState(false)

  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['sharedDashboard', id, filters, draft],
    queryFn: () => getSharedDashboard(id, filters, draft),
    placeholderData: keepPreviousData,
  })
  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const typeBySlug = useMemo(() => new Map(itemTypes.map((t) => [t.slug, t])), [itemTypes])
  const dashboardTables = useMemo(
    () =>
      (data?.tables ?? [])
        .map((t) => typeBySlug.get(t.slug))
        .filter((t): t is ItemTypeWithFields => !!t),
    [data?.tables, typeBySlug]
  )
  const filterSource = useSharedSource(id, dashboardTables, itemTypes)

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['sharedDashboard', id] })
    queryClient.invalidateQueries({ queryKey: ['sharedDashboards'] })
  }

  // Changes go to the person's own draft; the live view is read only
  const editable = !!data?.draft && data.draft.state === 'draft'
  const openDraft = useMutation({
    mutationFn: () => openSharedDashboardDraft(id),
    onSuccess: (d) => setDraft(d.id),
    onError: (e: Error) => toast.error(e.message),
  })

  const remove = useMutation({
    mutationFn: (chart: SharedChartWithData) => deleteSharedChart(id, chart.id, draft),
    onSuccess: (_, chart) => {
      refresh()
      toast.success(`Removed "${chart.title}"`, {
        action: {
          label: 'Undo',
          onClick: () =>
            addSharedChart(
              id,
              {
                table: chart.type_slug,
                title: chart.title,
                kind: chart.kind,
                config: chart.config,
              },
              draft
            )
              .then(refresh)
              .catch((e: Error) => toast.error(e.message)),
        },
      })
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const move = useMutation({
    mutationFn: ({ from, to }: { from: number; to: number }) => {
      const ids = (data?.charts ?? []).map((c) => c.id)
      const [moved] = ids.splice(from, 1)
      ids.splice(to, 0, moved)
      return reorderSharedCharts(id, ids, draft)
    },
    onSuccess: refresh,
    onError: (e: Error) => {
      refresh()
      toast.error(e.message)
    },
  })

  const removeDashboard = useMutation({
    mutationFn: () => deleteSharedDashboard(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['sharedDashboards'] })
      toast.success(`Deleted "${data?.name}"`)
      navigate('/dashboards')
    },
    onError: (e: Error) => toast.error(e.message),
  })

  if (isLoading) {
    return <div className="p-6 animate-pulse text-muted-foreground">Counting records…</div>
  }
  if (isError || !data) {
    return (
      <div className="p-6 space-y-2">
        <p className="text-destructive">Couldn't load the dashboard: {(error as Error)?.message}</p>
        {filters.length > 0 && (
          <button className="text-sm underline mr-4" onClick={() => setFilters([])}>
            Clear the filters
          </button>
        )}
        <Link to="/dashboards" className="text-sm underline">
          All dashboards
        </Link>
      </div>
    )
  }

  const charts = data.charts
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
        editable={editable}
        onEdit={() =>
          chart.kind === 'note'
            ? setNoteEditor({ host: chart.type_slug, chart })
            : setBuilder({ itemType, chart })
        }
        onDelete={() => remove.mutate(chart)}
        onMove={(dir) => move.mutate({ from: i, to: i + dir })}
        dashboardFilters={chart.filters}
        onFilter={(add) => setFilters([...filters, ...add])}
        note={skippedNote(chart, filterSource.nameOf)}
      />
    )
  }

  return (
    <div className="h-full overflow-auto print:h-auto print:overflow-visible">
      <div className="px-6 py-4 border-b flex items-start justify-between gap-4">
        <div className="min-w-0">
          <Link
            to="/dashboards"
            className="text-xs text-muted-foreground hover:text-foreground inline-flex items-center gap-1 print:hidden"
          >
            <ArrowLeft className="h-3 w-3" />
            All dashboards
          </Link>
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <LayoutDashboard className="h-5 w-5 shrink-0" />
            <span className="truncate">{data.name}</span>
          </h2>
          {data.description && <p className="text-sm text-muted-foreground">{data.description}</p>}
          <p className="text-xs text-muted-foreground mt-1 hidden print:block">
            Printed {new Date().toLocaleString()}
            {filters.length > 0 &&
              ` · ${filters.map((f) => describeFilter(filterSource.nameOf, f)).join(' · ')}`}
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0 print:hidden">
          <Button size="sm" variant="outline" onClick={() => setReportsOpen(true)}>
            <CalendarClock className="h-4 w-4 mr-1" />
            Reports
          </Button>
          <Button size="sm" variant="outline" onClick={() => printToPdf(data.name)}>
            <FileDown className="h-4 w-4 mr-1" />
            Save as PDF
          </Button>
          <Button size="sm" variant="outline" onClick={() => setApproversOpen(true)}>
            <UserCheck className="h-4 w-4 mr-1" />
            Owner and approvers
          </Button>
          {editable && (
            <Button size="sm" variant="ghost" onClick={() => setRenaming(true)} aria-label="Rename">
              <Pencil className="h-4 w-4" />
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            aria-label="Delete dashboard"
            onClick={() => {
              if (window.confirm(`Delete "${data.name}"? Its charts go with it.`))
                removeDashboard.mutate()
            }}
          >
            <Trash2 className="h-4 w-4" />
          </Button>
          <Button
            size="sm"
            variant="outline"
            className={editable ? undefined : 'hidden'}
            disabled={!itemTypes.length}
            onClick={() =>
              setNoteEditor({ host: charts[0]?.type_slug ?? itemTypes[0].slug, chart: null })
            }
          >
            <MessageSquareText className="h-4 w-4 mr-1" />
            Add commentary
          </Button>
          {editable && (
            <Button size="sm" onClick={() => setPickTable(true)}>
              <Plus className="h-4 w-4 mr-1" />
              Add chart
            </Button>
          )}
        </div>
      </div>

      <div className="px-6 pt-3 print:hidden">
        <DraftBar
          what="dashboard"
          draft={data.draft}
          openDraft={data.open_draft}
          onEdit={() => openDraft.mutate()}
          editing={openDraft.isPending}
          onLeave={() => setDraft(null)}
          invalidate={refresh}
        />
      </div>

      {charts.length > 0 && (
        <div className="px-6 pt-3 print:hidden">
          <SourceFilterChips
            source={filterSource}
            filters={filters}
            onChange={setFilters}
            addLabel={filters.length ? 'Add filter' : 'Filter dashboard'}
          />
        </div>
      )}

      <div className="p-4 space-y-4">
        {charts.length === 0 ? (
          <div className="border border-dashed rounded-xl p-10 text-center space-y-3">
            <BarChart3 className="h-8 w-8 mx-auto text-muted-foreground" />
            <div className="font-medium">No charts yet</div>
            <p className="text-sm text-muted-foreground max-w-md mx-auto">
              Add charts from any table here, or use "Add to a shared dashboard" on a chart of a
              table's Dashboard tab.
            </p>
            {editable && (
              <Button size="sm" onClick={() => setPickTable(true)}>
                <Plus className="h-4 w-4 mr-1" />
                Add chart
              </Button>
            )}
          </div>
        ) : (
          <>
            {charts.some((c) => c.kind === 'kpi') && (
              <div className="grid gap-4 grid-cols-2 lg:grid-cols-4 print:grid-cols-4">
                {charts.map((chart, i) => chart.kind === 'kpi' && card(chart, i))}
              </div>
            )}
            <div className="grid gap-4 lg:grid-cols-2 print:grid-cols-2">
              {charts.map((chart, i) => chart.kind !== 'kpi' && card(chart, i))}
            </div>
          </>
        )}
      </div>

      <Dialog open={pickTable} onOpenChange={setPickTable}>
        <DialogContent className="max-w-sm">
          <DialogHeader>
            <DialogTitle>Which table should the chart count?</DialogTitle>
            <DialogDescription>
              The chart can still use columns from tables this one links to.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-1">
            {itemTypes.map((t) => {
              const Icon = tableIcon(t.icon)
              return (
                <button
                  key={t.slug}
                  className="w-full text-left rounded-md border px-3 py-2 hover:bg-accent flex items-center gap-2"
                  onClick={() => {
                    setPickTable(false)
                    setBuilder({ itemType: t, chart: null })
                  }}
                >
                  <Icon className="h-4 w-4 text-muted-foreground" />
                  {t.name}
                </button>
              )
            })}
          </div>
        </DialogContent>
      </Dialog>

      {noteEditor && (
        <NoteDialog
          open
          onOpenChange={(o) => !o && setNoteEditor(null)}
          hostSlug={noteEditor.host}
          defaultTable={noteEditor.host}
          chart={noteEditor.chart}
          saveTo={async (input) => {
            const saved = noteEditor.chart
              ? await updateSharedChart(id, noteEditor.chart.id, input, draft)
              : await addSharedChart(id, { ...input, table: noteEditor.host }, draft)
            refresh()
            return saved
          }}
        />
      )}

      {builder && (
        <ChartDialog
          open
          onOpenChange={(o) => !o && setBuilder(null)}
          itemType={builder.itemType}
          chart={builder.chart}
          saveTo={async (input) => {
            const saved = builder.chart
              ? await updateSharedChart(id, builder.chart.id, input, draft)
              : await addSharedChart(id, { ...input, table: builder.itemType.slug }, draft)
            refresh()
            return saved
          }}
        />
      )}
      <DashboardDetailsDialog
        open={renaming}
        onOpenChange={setRenaming}
        dashboard={data}
        draft={draft}
      />
      <DashboardApproversDialog
        open={approversOpen}
        onOpenChange={setApproversOpen}
        dashboardId={id}
        draft={editable ? draft : null}
        onSaved={refresh}
      />
      <ReportsDialog
        open={reportsOpen}
        onOpenChange={setReportsOpen}
        dashboardId={id}
        filters={filters}
        nameOf={filterSource.nameOf}
      />
    </div>
  )
}
