import { useEffect, useRef } from 'react'
import * as echarts from 'echarts/core'
import { BarChart, LineChart, PieChart, ScatterChart } from 'echarts/charts'
import {
  AriaComponent,
  DataZoomComponent,
  GridComponent,
  LegendComponent,
  TooltipComponent,
} from 'echarts/components'
import { SVGRenderer } from 'echarts/renderers'
import type { EChartsCoreOption } from 'echarts/core'
import { BASE_OPTION } from '@/lib/chartTheme'

// Only the pieces the dashboards use, so the bundle stays small
echarts.use([
  BarChart,
  LineChart,
  PieChart,
  ScatterChart,
  AriaComponent,
  DataZoomComponent,
  GridComponent,
  LegendComponent,
  TooltipComponent,
  SVGRenderer,
])

export type { EChartsCoreOption }

/** What was clicked: the data point's index and its series' index. */
export interface ChartClick {
  dataIndex: number
  seriesIndex: number
  /** Position in the chart's box, for placing a menu */
  x: number
  y: number
}

/** An ECharts chart that fills its box, follows resizes and reports clicks. */
export function EChart({
  option,
  height,
  onClick,
  label,
}: {
  option: EChartsCoreOption
  height: number
  onClick?: (click: ChartClick) => void
  label: string
}) {
  const ref = useRef<HTMLDivElement>(null)
  const chart = useRef<echarts.ECharts | null>(null)
  const clickRef = useRef(onClick)
  clickRef.current = onClick

  useEffect(() => {
    if (!ref.current) return
    const c = echarts.init(ref.current, null, { renderer: 'svg' })
    chart.current = c
    c.on('click', (p) => {
      const e = p.event?.event as MouseEvent | undefined
      const box = ref.current?.getBoundingClientRect()
      clickRef.current?.({
        dataIndex: p.dataIndex,
        seriesIndex: p.seriesIndex ?? 0,
        x: e && box ? e.clientX - box.left : 0,
        y: e && box ? e.clientY - box.top : 0,
      })
    })
    const observer = new ResizeObserver(() => c.resize())
    observer.observe(ref.current)
    return () => {
      observer.disconnect()
      c.dispose()
      chart.current = null
    }
  }, [])

  useEffect(() => {
    const o = option as Record<string, unknown>
    chart.current?.setOption(
      {
        ...BASE_OPTION,
        ...o,
        legend: { ...BASE_OPTION.legend, ...(o.legend as object) },
        tooltip: { ...BASE_OPTION.tooltip, ...(o.tooltip as object) },
      },
      true
    )
  }, [option])

  useEffect(() => {
    chart.current?.resize()
  }, [height])

  return (
    <div
      ref={ref}
      role="img"
      aria-label={label}
      style={{ height, cursor: onClick ? 'pointer' : undefined }}
      className="w-full"
    />
  )
}
