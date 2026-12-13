import { AlertTriangle } from 'lucide-react'
import type {
  ChartConfig,
  ChartData,
  ChartKind,
  GroupedChartConfig,
  GroupedChartData,
  KpiChartData,
  NoteConfig,
  NoteData,
  ProgressChartData,
  ScatterChartData,
} from '@/api/types'
import {
  BarChart,
  KpiTile,
  LineChart,
  PieChart,
  PivotTable,
  ProgressTable,
  ScatterChart,
  ScatterTable,
  TrendChart,
  type BucketClick,
} from './charts'
import { NoteBody } from './NoteBody'

/** Draws one chart's data in the form its kind asks for (or as a table). */
export function ChartBody({
  kind,
  config,
  data,
  asTable = false,
  onSelect,
  onPoint,
}: {
  kind: ChartKind
  config: ChartConfig
  data: ChartData
  asTable?: boolean
  /** A bar, slice, part or pivot cell was clicked */
  onSelect?: (click: BucketClick) => void
  /** A scatter point was clicked: the record's id */
  onPoint?: (id: string) => void
}) {
  if ('problem' in data) {
    return (
      <div className="flex items-center gap-2 text-sm text-warning py-6">
        <AlertTriangle className="h-4 w-4" />
        {data.problem}
      </div>
    )
  }
  if (kind === 'note') return <NoteBody config={config as NoteConfig} data={data as NoteData} />
  if (kind === 'line') {
    const d = data as ProgressChartData
    return asTable ? <ProgressTable data={d} /> : <LineChart data={d} />
  }
  if (kind === 'kpi') return <KpiTile data={data as KpiChartData} />
  if (kind === 'scatter') {
    const d = data as ScatterChartData
    if (d.points.length === 0) {
      return (
        <p className="text-sm text-muted-foreground py-6">
          No records have both {d.x.name.toLowerCase()} and {d.y.name.toLowerCase()} yet.
        </p>
      )
    }
    return asTable ? (
      <ScatterTable data={d} />
    ) : (
      <ScatterChart data={d} onSelect={onPoint && ((p) => onPoint(p.id))} />
    )
  }
  const d = data as GroupedChartData
  if (d.buckets.length === 0) {
    return <p className="text-sm text-muted-foreground py-6">No records match.</p>
  }
  // Past days can't open today's records, so history has no click-through
  if (kind === 'history') {
    return asTable ? <PivotTable data={d} /> : <TrendChart data={d} cumulative={false} />
  }
  if (asTable || kind === 'table') {
    return <PivotTable data={d} heat={kind === 'table'} onSelect={onSelect} />
  }
  if (kind === 'pie') return <PieChart data={d} onSelect={onSelect} />
  if (kind === 'trend') {
    return (
      <TrendChart
        data={d}
        cumulative={!!(config as GroupedChartConfig).cumulative}
        onSelect={onSelect}
      />
    )
  }
  return <BarChart data={d} onSelect={onSelect} />
}
