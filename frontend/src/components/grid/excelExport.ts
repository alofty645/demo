import type { GridApi, IRowNode } from 'ag-grid-community'
import type { HydratedItem, ItemTypeWithFields } from '@/api/types'
import { FORMAT_COLORS, type RowColours } from '@/lib/formatRules'
import { lifecycleLabel } from '@/lib/lifecycle'
import { buildXlsx, type XlsxCell, type XlsxStyle } from '@/lib/xlsx'
import { isGroupRow, type Subtotal } from './grouping'

const excelFill = (c: string | null | undefined) =>
  c ? (FORMAT_COLORS.find((x) => x.key === c)?.excel ?? null) : null

/**
 * Download the grid as .xlsx, as the person sees it: the shown columns in
 * their order and widths, the filtered and sorted rows, group headers with
 * subtotals, rule colours, real numbers and dates, the ID columns frozen and
 * a filter on the header row.
 */
export function exportGridToExcel(
  api: GridApi,
  itemType: ItemTypeWithFields,
  coloursOf: (api: GridApi, node: IRowNode) => RowColours | null,
  subtotals: { totals: Map<string, Map<string, Subtotal>>; counts: Map<string, number> }
): void {
  const columns = api.getAllDisplayedColumns().filter((c) => !c.getColId().startsWith('_'))
  const fieldOf = (colId: string) => itemType.fields.find((f) => f.key === colId)
  const pinned = columns.filter((c) => c.getPinned() === 'left').length

  const header = columns.map((c) => ({
    header: api.getDisplayNameForColumn(c, null) || c.getColId(),
    width: Math.min(Math.max(c.getActualWidth() / 7, 8), 60),
  }))
  // Lifecycle state isn't a grid column (the lock icon shows it); Excel gets it as text
  header.push({ header: 'Lifecycle', width: 12 })

  const rows: XlsxCell[][] = []
  api.forEachNodeAfterFilterAndSort((node) => {
    const data = node.data
    if (!data) return
    if (isGroupRow(data)) {
      const g = data.__group
      const bold: XlsxStyle = { bold: true, fill: 'FFEDEDED' }
      rows.push([
        ...columns.map((c, i): XlsxCell => {
          if (i === 0) {
            return { value: `${g.label} (${subtotals.counts.get(g.key) ?? 0})`, style: bold }
          }
          const t = subtotals.totals.get(g.key)?.get(c.getColId())
          const unit = fieldOf(c.getColId())?.config.unit
          return {
            value: t ? Math.round(t.sum * 1e6) / 1e6 : null,
            style: { ...bold, format: unit ? { unit } : null },
          }
        }),
        { value: null, style: bold },
      ])
      return
    }
    const item = data as HydratedItem
    const colours = coloursOf(api, node)
    const rowFill = excelFill(colours?.row)
    const cells = columns.map((c): XlsxCell => {
      const colId = c.getColId()
      const field = fieldOf(colId)
      const fill = excelFill(colours?.cells.get(colId)) ?? rowFill
      const raw = api.getCellValue({ rowNode: node, colKey: c })
      const style: XlsxStyle = { fill }
      if (
        field?.data_type === 'date' &&
        typeof raw === 'string' &&
        /^\d{4}-\d{2}-\d{2}$/.test(raw)
      ) {
        return { value: new Date(`${raw}T00:00:00Z`), style: { ...style, format: 'date' } }
      }
      if (typeof raw === 'number') {
        const lookup = item.lookups?.[colId]
        const unit =
          field?.config.unit ??
          (lookup && typeof lookup === 'object' && 'unit' in (lookup as object)
            ? (lookup as { unit?: string }).unit
            : undefined)
        return { value: raw, style: { ...style, format: unit ? { unit } : null } }
      }
      if (typeof raw === 'boolean') return { value: raw, style }
      const text = api.getCellValue({ rowNode: node, colKey: c, useFormatter: true })
      return { value: text == null ? null : String(text), style }
    })
    cells.push({ value: lifecycleLabel(item.lifecycle_state ?? 'Draft'), style: { fill: rowFill } })
    rows.push(cells)
  })

  const blob = buildXlsx({
    name: itemType.name,
    columns: header,
    rows,
    frozenColumns: pinned,
  })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `${itemType.slug}-${new Date().toISOString().slice(0, 10)}.xlsx`
  document.body.appendChild(a)
  a.click()
  a.remove()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
