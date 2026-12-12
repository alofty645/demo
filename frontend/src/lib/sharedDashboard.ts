import type { SharedChartWithData } from '@/api/types'

/** Save the page as PDF through the browser's print dialog, named after the dashboard. */
export function printToPdf(name: string) {
  const before = document.title
  document.title = name
  const restore = () => {
    document.title = before
    window.removeEventListener('afterprint', restore)
  }
  window.addEventListener('afterprint', restore)
  window.print()
}

/** "Not narrowed by Country": the dashboard filters a chart's table doesn't have. */
export function skippedNote(chart: SharedChartWithData, nameOf: (key: string) => string) {
  const skipped = [...new Set(chart.skipped_filters ?? [])]
  return skipped.length ? `Not narrowed by ${skipped.map(nameOf).join(', ')}` : undefined
}
