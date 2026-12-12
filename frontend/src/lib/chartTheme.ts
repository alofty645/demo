import { HEX } from '@/lib/dashboard'

/** Shared look for every chart: app fonts, muted axes and grid, popover-style tooltips. */
export const BASE_OPTION = {
  backgroundColor: 'transparent',
  textStyle: { fontFamily: 'ui-sans-serif, system-ui, sans-serif', color: HEX.muted, fontSize: 11 },
  aria: { enabled: true },
  animationDuration: 300,
  tooltip: {
    backgroundColor: HEX.popover,
    borderColor: HEX.grid,
    borderWidth: 1,
    padding: [6, 10],
    textStyle: { color: HEX.text, fontSize: 12 },
    extraCssText: 'border-radius: 6px; box-shadow: 0 8px 24px rgb(0 0 0 / 0.4);',
    confine: true,
  },
  legend: {
    top: 0,
    left: 0,
    icon: 'roundRect',
    itemWidth: 10,
    itemHeight: 10,
    itemGap: 14,
    textStyle: {
      color: HEX.muted,
      fontSize: 11,
      fontFamily: 'ui-sans-serif, system-ui, sans-serif',
    },
    type: 'scroll' as const,
    pageTextStyle: { color: HEX.muted },
  },
}

export const AXIS = {
  axisLine: { lineStyle: { color: HEX.grid } },
  axisTick: { show: false },
  axisLabel: { color: HEX.muted, fontSize: 11, hideOverlap: true },
  splitLine: { lineStyle: { color: HEX.grid, type: 'dashed' as const } },
}
