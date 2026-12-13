import { useState, useEffect, useMemo, useCallback, useRef } from 'react'
import { useParams, useSearchParams } from 'react-router-dom'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { AgGridReact } from 'ag-grid-react'
import type {
  ColDef,
  CellClassParams,
  CellValueChangedEvent,
  GridReadyEvent,
  GridApi,
  IFilter,
  IRowNode,
  PostSortRowsParams,
  RowClassParams,
} from 'ag-grid-community'
import { themeQuartz } from 'ag-grid-community'
import { toast } from 'sonner'
import {
  Camera,
  ChevronDown,
  Download,
  Paintbrush,
  Search,
  FileSpreadsheet,
  Filter,
  LayoutDashboard,
  Plus,
  Table2,
  Redo2,
  Undo2,
  UserRound,
  X,
} from 'lucide-react'
import {
  getItemType,
  listItems,
  listItemTypes,
  createItem,
  getIssueItems,
  getBucketRecords,
  getTableOwner,
  openTableDraft,
  setRecordOwner,
  setTableOwner,
} from '@/api/client'
import { OwnerPicker } from '@/components/owners/OwnerPicker'
import type {
  OwnerRef,
  HydratedItem,
  FieldDefinition,
  IssueKind,
  LinkValue,
  ChartSelection,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { DashboardView } from '@/components/dashboard/DashboardView'
import { DraftBar } from '@/components/design/DraftBar'
import { useDesignParam } from '@/lib/draftParam'
import { useCurrentUser } from '@/lib/actor'
import { AddColumnDialog } from '@/components/dialogs/AddColumnDialog'
import { RecordInspectorSheet } from '@/components/dialogs/RecordInspectorSheet'
import { NewRecordDialog } from '@/components/dialogs/NewRecordDialog'
import { ImportDialog } from '@/components/dialogs/ImportDialog'
import { SaveBaselineDialog } from '@/components/dialogs/SaveBaselineDialog'
import { FILLABLE, parseClipboardTable, planPaste } from '@/components/grid/pasteHandler'
import { fillSeries } from '@/components/grid/fillSeries'
import {
  type RangeBounds,
  isMultiCell,
  rangeBounds,
  rangeStats,
  rowsIn,
} from '@/components/grid/cellRange'
import { type CellWrite, useCellHistory } from '@/components/grid/useCellHistory'
import { suppressExcelKeys, useCellRange } from '@/components/grid/useCellRange'
import { StatusBar } from '@/components/grid/StatusBar'
import { ColumnsMenu } from '@/components/grid/ColumnsMenu'
import { ViewsMenu } from '@/components/grid/ViewsMenu'
import { FormattingDialog } from '@/components/grid/FormattingDialog'
import { FindReplaceDialog, type Match } from '@/components/grid/FindReplaceDialog'
import {
  type GridRow,
  type Subtotal,
  SUBTOTAL_TYPES,
  LIFECYCLE_GROUP,
  computeSubtotals,
  groupRows,
  groupableFields,
  isGroupRow,
  regroupAfterSort,
} from '@/components/grid/grouping'
import { exportGridToExcel } from '@/components/grid/excelExport'
import { getFormatRules } from '@/api/client'
import { type RowColours, rowColours } from '@/lib/formatRules'
import { useSavedViews } from '@/components/grid/useSavedViews'
import { ISSUE_LABELS } from '@/lib/quality'
import { cn } from '@/lib/utils'
import { isLocked } from '@/lib/lifecycle'
import { WINDCHILL_NOUN, windchillKind } from '@/lib/windchill'
import { WindchillMark } from '@/components/windchill/WindchillMark'
import {
  InspectCellRenderer,
  LockCellRenderer,
  CodeCellRenderer,
  OwnerCellRenderer,
  RevisionCellRenderer,
  GroupLabelCell,
  SubtotalCell,
  EmptyCell,
} from '@/components/grid/tableCells'
import { createColumnDef } from '@/components/grid/tableColumns'

// Dark theme for AG Grid matching shadcn
const darkTheme = themeQuartz.withParams({
  backgroundColor: 'oklch(0.145 0 0)',
  foregroundColor: 'oklch(0.985 0 0)',
  borderColor: 'oklch(0.269 0 0)',
  headerBackgroundColor: 'oklch(0.18 0 0)',
  headerTextColor: 'oklch(0.985 0 0)',
  oddRowBackgroundColor: 'oklch(0.16 0 0)',
  rowHoverColor: 'oklch(0.2 0 0)',
  selectedRowBackgroundColor: 'oklch(0.25 0 0)',
  fontFamily: 'ui-sans-serif, system-ui, sans-serif',
  fontSize: 13,
  headerFontSize: 12,
  cellHorizontalPadding: 12,
  headerColumnResizeHandleColor: 'oklch(0.4 0 0)',
})

export function TableView() {
  const { slug } = useParams<{ slug: string }>()
  const [searchParams, setSearchParams] = useSearchParams()
  const selectedItemId = searchParams.get('item')
  const issueKind = searchParams.get('issue') as IssueKind | 'any' | null
  const issueField = searchParams.get('field')
  // The dashboard is the table's main screen; links to a record or a data
  // quality issue open the grid.
  const view = searchParams.get('view') ?? (selectedItemId || issueKind ? 'table' : 'dashboard')
  const queryClient = useQueryClient()

  // Pin the grid in the URL once a link opened it, so closing the record or
  // clearing the filter stays on the grid.
  useEffect(() => {
    if (!searchParams.get('view') && (selectedItemId || issueKind)) {
      setSearchParams(
        (prev) => {
          const next = new URLSearchParams(prev)
          next.set('view', 'table')
          return next
        },
        { replace: true }
      )
    }
  }, [searchParams, selectedItemId, issueKind, setSearchParams])

  const setView = useCallback(
    (v: string) =>
      setSearchParams((prev) => {
        const next = new URLSearchParams(prev)
        if (v === 'dashboard') next.delete('view')
        else next.set('view', v)
        return next
      }),
    [setSearchParams]
  )

  const [addColumnOpen, setAddColumnOpen] = useState(false)
  const [formattingOpen, setFormattingOpen] = useState(false)
  const [findOpen, setFindOpen] = useState<null | 'find' | 'replace'>(null)
  // Group by a column, with subtotals; collapsed groups by key
  const [groupBy, setGroupByState] = useState<string | null>(null)
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set())
  const setGroupBy = useCallback((key: string | null) => {
    setGroupByState(key)
    setCollapsed(new Set())
  }, [])
  const [rulesField, setRulesField] = useState<FieldDefinition | null>(null)
  const [newRecordOpen, setNewRecordOpen] = useState(false)
  const [gridApi, setGridApi] = useState<GridApi | null>(null)
  const [importOpen, setImportOpen] = useState(false)
  // Baseline dialog: null = closed; filteredIds null = grid shows every record
  const [baselineScope, setBaselineScope] = useState<{ filteredIds: string[] | null } | null>(null)

  const { data: itemType, isLoading: typeLoading } = useQuery({
    queryKey: ['itemType', slug],
    queryFn: () => getItemType(slug!),
    enabled: !!slug,
  })

  // Table design (columns, rules, formatting, owner, approvers) changes in a
  // draft named by `?design=`; the grid itself always shows live data
  const [design, setDesign] = useDesignParam()
  const me = useCurrentUser()
  const { data: designType } = useQuery({
    queryKey: ['itemType', slug, design],
    queryFn: () => getItemType(slug!, design),
    enabled: !!slug && !!design,
  })
  const myDesign =
    design && designType?.draft?.author_id === me?.id && designType?.draft?.state === 'draft'
      ? design
      : null
  const refreshDesign = useCallback(() => {
    queryClient.invalidateQueries({ queryKey: ['itemType', slug] })
    queryClient.invalidateQueries({ queryKey: ['tableOwner', slug] })
    queryClient.invalidateQueries({ queryKey: ['formatRules', slug] })
  }, [queryClient, slug])
  /** Run `then` with the person's table design draft, opening it if needed. */
  const withDesign = useCallback(
    async (then: (draftId: string) => void) => {
      if (myDesign) return then(myDesign)
      try {
        const d = await openTableDraft(slug!)
        if (d.state !== 'draft') {
          toast.error('Your table design draft is waiting on review; it can change once decided')
          return
        }
        setDesign(d.id)
        refreshDesign()
        then(d.id)
      } catch (e) {
        toast.error((e as Error).message)
      }
    },
    [myDesign, slug, setDesign, refreshDesign]
  )
  const withDesignRef = useRef(withDesign)
  useEffect(() => {
    withDesignRef.current = withDesign
  }, [withDesign])
  const openDesign = useMutation({
    mutationFn: () => openTableDraft(slug!),
    onSuccess: (d) => {
      setDesign(d.id)
      refreshDesign()
    },
    onError: (e: Error) => toast.error(e.message),
  })
  // Windchill tables are read-only copies of Windchill objects
  const fromWindchill = windchillKind(itemType)

  const { data: allItemTypes = [] } = useQuery({
    queryKey: ['itemTypes'],
    queryFn: listItemTypes,
  })

  const { data: items = [], isLoading: itemsLoading } = useQuery({
    queryKey: ['items', slug],
    queryFn: () => listItems(slug!),
    enabled: !!slug,
  })

  // Owners: the table's default, and records' own owners for the selected rows
  const { data: tableOwner } = useQuery({
    queryKey: ['tableOwner', slug, design],
    queryFn: () => getTableOwner(slug!, design),
    enabled: !!slug,
  })
  const changeTableOwner = useMutation({
    mutationFn: ({ owner, draft }: { owner: OwnerRef | null; draft: string }) =>
      setTableOwner(slug!, owner, draft),
    onSuccess: (saved) => {
      queryClient.invalidateQueries({ queryKey: ['tableOwner', slug] })
      queryClient.invalidateQueries({ queryKey: ['itemType', slug] })
      queryClient.invalidateQueries({ queryKey: ['items', slug] })
      queryClient.invalidateQueries({ queryKey: ['my-work'] })
      toast.success(
        saved.owner
          ? `Owner ${saved.owner.name} added to your table design draft`
          : 'Removing the table owner is in your table design draft',
        { description: "It takes effect once the table's approvers approve it." }
      )
    },
    onError: (e: Error) =>
      toast.error("Couldn't change the table owner", { description: e.message }),
  })
  const changeRecordOwner = useMutation({
    mutationFn: ({ ids, owner }: { ids: string[]; owner: OwnerRef | null }) =>
      setRecordOwner(ids, owner),
    onSuccess: (saved) => {
      queryClient.invalidateQueries({ queryKey: ['items', slug] })
      queryClient.invalidateQueries({ queryKey: ['my-work'] })
      toast.success(
        `Owner set on ${saved.length} record${saved.length === 1 ? '' : 's'}` +
          (saved[0]?.owner ? `: ${saved[0].owner.name}` : '')
      )
    },
    onError: (e: Error) => toast.error("Couldn't set the owner", { description: e.message }),
  })

  // Dashboard drill-down: only the records behind one data quality count
  const { data: issueIds } = useQuery({
    queryKey: ['issueItems', slug, issueKind, issueField],
    queryFn: () => getIssueItems(slug!, issueKind === 'any' ? null : issueKind, issueField),
    enabled: !!slug && !!issueKind,
  })

  // Dashboard click-through: only the records behind one bar or pie slice
  const chartSelRaw = searchParams.get('chart_sel')
  const chartLabel = searchParams.get('chart_label')
  const chartSel = useMemo<ChartSelection | null>(() => {
    try {
      return chartSelRaw ? JSON.parse(chartSelRaw) : null
    } catch {
      return null
    }
  }, [chartSelRaw])
  const chartBy = chartSel?.group_by ?? null
  const { data: bucketIds } = useQuery({
    queryKey: ['bucketItems', slug, chartSelRaw],
    queryFn: () => getBucketRecords(slug!, chartSel!),
    enabled: !!slug && !!chartSel,
  })
  const clearChartFilter = useCallback(() => {
    setSearchParams((prev) => {
      const next = new URLSearchParams(prev)
      next.delete('chart_sel')
      next.delete('chart_label')
      return next
    })
  }, [setSearchParams])

  const clearIssueFilter = useCallback(() => {
    setSearchParams((prev) => {
      const next = new URLSearchParams(prev)
      next.delete('issue')
      next.delete('field')
      return next
    })
  }, [setSearchParams])

  // An edit can fix (or break) a rule: refresh the dashboard and any drill-down
  const invalidateQuality = useCallback(() => {
    queryClient.invalidateQueries({ queryKey: ['quality'] })
    queryClient.invalidateQueries({ queryKey: ['issueItems', slug] })
    queryClient.invalidateQueries({ queryKey: ['bucketItems', slug] })
    queryClient.invalidateQueries({ queryKey: ['dashboard', slug] })
  }, [queryClient, slug])

  // Bumped after a refused save: rebuilding the row objects makes the grid drop
  // the rejected value even when the refetched data is unchanged.
  const [rowDataVersion, setRowDataVersion] = useState(0)

  const reloadItems = useCallback(() => {
    setRowDataVersion((v) => v + 1)
    queryClient.invalidateQueries({ queryKey: ['items', slug] })
    queryClient.invalidateQueries({ queryKey: ['item'] })
  }, [queryClient, slug])

  // Every grid write (typing, links, paste, fill, clear) saves through here
  // and can be undone with Ctrl+Z
  const history = useCellHistory({
    slug,
    fields: itemType?.fields ?? [],
    gridApi,
    queryClient,
    onSaved: invalidateQuality,
    reloadItems,
  })
  const { write: writeCells, cellErrors } = history

  const fieldName = useCallback(
    (key: string) => itemType?.fields.find((f) => f.key === key)?.name ?? key,
    [itemType]
  )

  const saveLinks = useCallback(
    (id: string, fieldKey: string, value: LinkValue) => {
      const code = items.find((i) => i.id === id)?.item_code ?? ''
      writeCells(
        [{ id, key: fieldKey, after: value }],
        `Edit ${fieldName(fieldKey)} on ${code}`,
        'link'
      )
    },
    [writeCells, items, fieldName]
  )

  const createMutation = useMutation({
    mutationFn: (itemCode?: string) => createItem(slug!, itemCode ? { item_code: itemCode } : {}),
    onSuccess: (newItem) => {
      queryClient.invalidateQueries({ queryKey: ['items', slug] })
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      // Focus the new row for inline editing
      setTimeout(() => {
        if (gridApi) {
          const rowNode = gridApi.getRowNode(newItem.id)
          if (rowNode) {
            gridApi.ensureNodeVisible(rowNode, 'middle')
            gridApi.setNodesSelected({ nodes: [rowNode], newValue: true })
            // Start editing the first editable field
            const firstEditableField = itemType?.fields.find(
              (f) => f.data_type !== 'lookup' && f.data_type !== 'formula'
            )
            if (firstEditableField) {
              gridApi.startEditingCell({
                rowIndex: rowNode.rowIndex!,
                colKey: firstEditableField.key,
              })
            }
          }
        }
      }, 100)
    },
    onError: (error: Error) => {
      // The ID dialog shows its own errors inline
      if (itemType?.id_mode !== 'user') toast.error(error.message)
    },
  })

  const handleAddRow = () => {
    if (itemType?.id_mode === 'user') {
      setNewRecordOpen(true)
    } else {
      createMutation.mutate(undefined)
    }
  }

  const handleCellValueChanged = useCallback(
    (event: CellValueChangedEvent) => {
      const { data, colDef, newValue, oldValue } = event
      if (newValue === oldValue) return

      const fieldKey = colDef.field as string
      if (!fieldKey || fieldKey.startsWith('_')) return

      // Find the field definition
      const field = itemType?.fields.find((f) => f.key === fieldKey)
      if (!field) return

      // Format value based on type
      let formattedValue = newValue
      if (field.data_type === 'unit_number' && typeof newValue === 'number') {
        formattedValue = { value: newValue, unit: field.config.unit }
      }

      const row = data as HydratedItem
      writeCells(
        [{ id: row.id, key: fieldKey, after: formattedValue }],
        `Edit ${field.name} on ${row.item_code}`
      )
    },
    [itemType, writeCells]
  )

  const handleInspect = useCallback(
    (itemId: string) => {
      setSearchParams((prev) => {
        const next = new URLSearchParams(prev)
        next.set('item', itemId)
        return next
      })
    },
    [setSearchParams]
  )

  const handleCloseInspector = useCallback(() => {
    setSearchParams((prev) => {
      const next = new URLSearchParams(prev)
      next.delete('item')
      return next
    })
  }, [setSearchParams])

  // Excel-style cell selection; its block feeds paste, fill, clear, copy and the status bar
  const cells = useCellRange(gridApi, {
    onFill: (b, toRow) => fillCells(b, b.bottom + 1, toRow, 'series'),
    onFillDown: (b) => {
      // Ctrl+D: the top row copied down the selection, or the row above into one row
      if (b.bottom > b.top) fillCells({ ...b, bottom: b.top }, b.top + 1, b.bottom, 'copy')
      else if (b.top > 0)
        fillCells({ ...b, top: b.top - 1, bottom: b.top - 1 }, b.top, b.top, 'copy')
    },
    onClear: (b) => clearCells(b),
    onUndo: () => history.undo(),
    onRedo: () => history.redo(),
  })

  const rangeOf = cells.bounds

  /** Paste a block copied from Excel onto the selection. All rows save together or none do. */
  const handlePaste = useCallback(
    async (event: React.ClipboardEvent) => {
      if (!gridApi || !itemType || !slug) return
      // Leave pastes into text boxes (column filters, cell editors) to the browser
      const target = event.target as HTMLElement
      if (target.closest('input, textarea, [contenteditable="true"]')) return
      if (gridApi.getEditingCells().length > 0) return
      const b = rangeOf()
      const focused = gridApi.getFocusedCell()
      const start = b
        ? { rowIndex: b.top, colId: b.columns[b.left].getColId() }
        : focused && { rowIndex: focused.rowIndex, colId: focused.column.getColId() }
      if (!start) return
      const text = event.clipboardData.getData('text/plain')
      if (!text) return
      event.preventDefault()

      let block = parseClipboardTable(text)
      // One copied cell fills the whole selection, as in Excel
      if (b && block.length === 1 && block[0].length === 1) {
        const value = block[0][0]
        block = Array.from({ length: b.bottom - b.top + 1 }, () =>
          Array.from({ length: b.right - b.left + 1 }, () => value)
        )
      }
      const plan = planPaste(gridApi, block, itemType.fields, start, (row) => row.updated_at)
      const notes: string[] = []
      if (plan.skippedLocked)
        notes.push(`${plan.skippedLocked} locked row${plan.skippedLocked > 1 ? 's' : ''} skipped`)
      if (plan.skippedColumns)
        notes.push(
          `${plan.skippedColumns} column${plan.skippedColumns > 1 ? 's' : ''} ignored (no room, links or IDs)`
        )
      if (plan.skippedRows)
        notes.push(
          `${plan.skippedRows} row${plan.skippedRows > 1 ? 's' : ''} past the last record not added`
        )
      if (plan.updates.length === 0) {
        toast.info('Nothing to paste here', { description: notes.join(' · ') || undefined })
        return
      }
      const writes = plan.updates.flatMap((u) =>
        Object.entries(u.properties).map(([key, after]) => ({ id: u.id, key, after }))
      )
      const label = `Paste ${writes.length} cell${writes.length === 1 ? '' : 's'}`
      if (await writeCells(writes, label)) {
        toast.success(`Pasted ${writes.length} cells into ${plan.updates.length} rows`, {
          description: [...notes, 'Ctrl+Z to undo'].join(' · '),
        })
      }
    },
    [gridApi, itemType, slug, writeCells, rangeOf]
  )

  /**
   * Write values derived from the `source` rows into rows `from`..`to` of the
   * same columns: the fill handle ('series') and Ctrl+D ('copy').
   */
  const fillCells = useCallback(
    async (source: RangeBounds, from: number, to: number, mode: 'series' | 'copy') => {
      if (!gridApi || !itemType) return
      const cols = source.columns.slice(source.left, source.right + 1)
      const sourceRows = rowsIn(gridApi, source)
      const targetRows = rowsIn(gridApi, { top: from, bottom: to })
      const writes: CellWrite[] = []
      let locked = 0
      let skippedCols = 0
      for (const col of cols) {
        const field = itemType.fields.find((f) => f.key === col.getColDef().field)
        if (!field || !FILLABLE.has(field.data_type)) {
          skippedCols++
          continue
        }
        const values = sourceRows.map((n) => gridApi.getCellValue({ rowNode: n, colKey: col }))
        const filled = fillSeries(
          values,
          targetRows.length,
          mode === 'copy' ? 'copy' : field.data_type
        )
        targetRows.forEach((node, i) => {
          if (isLocked(node.data?.lifecycle_state)) return
          writes.push({ id: node.data!.id, key: field.key, after: filled[i] ?? null })
        })
      }
      locked = targetRows.filter((n) => isLocked(n.data?.lifecycle_state)).length
      const notes: string[] = []
      if (locked) notes.push(`${locked} locked row${locked > 1 ? 's' : ''} skipped`)
      if (skippedCols)
        notes.push(
          `${skippedCols} column${skippedCols > 1 ? 's' : ''} skipped (links, lookups, IDs)`
        )
      if (writes.length === 0) {
        toast.info('Nothing to fill here', { description: notes.join(' · ') || undefined })
        return
      }
      const label = `Fill ${writes.length} cell${writes.length === 1 ? '' : 's'}`
      if (await writeCells(writes, label)) {
        toast.success(label, { description: [...notes, 'Ctrl+Z to undo'].join(' · ') })
      }
    },
    [gridApi, itemType, writeCells]
  )

  /** Delete or Backspace: blank every editable cell in the selection. */
  const clearCells = useCallback(
    async (b: RangeBounds) => {
      if (!gridApi || !itemType) return
      const cols = b.columns.slice(b.left, b.right + 1)
      const rows = rowsIn(gridApi, b).filter((n) => !isLocked(n.data?.lifecycle_state))
      // A single link cell can be cleared too; in a block, links are left alone
      if (rows.length === 1 && cols.length === 1) {
        const field = itemType.fields.find((f) => f.key === cols[0].getColDef().field)
        if (field?.data_type === 'record_link') {
          saveLinks(rows[0].data!.id, field.key, field.config.allow_multiple ? [] : null)
          return
        }
      }
      const writes: CellWrite[] = []
      for (const col of cols) {
        const field = itemType.fields.find((f) => f.key === col.getColDef().field)
        if (!field || !FILLABLE.has(field.data_type)) continue
        for (const node of rows) writes.push({ id: node.data!.id, key: field.key, after: null })
      }
      if (writes.length === 0) return
      const label = `Clear ${writes.length} cell${writes.length === 1 ? '' : 's'}`
      if ((await writeCells(writes, label)) && writes.length > 1) {
        toast.success(label, { description: 'Ctrl+Z to undo' })
      }
    },
    [gridApi, itemType, writeCells, saveLinks]
  )

  const exportCsv = useCallback(() => {
    if (!gridApi || !slug) return
    const columnKeys = gridApi
      .getAllDisplayedColumns()
      .map((c) => c.getColId())
      .filter((id) => !id.startsWith('_'))
    gridApi.exportDataAsCsv({
      fileName: `${slug}-${new Date().toISOString().slice(0, 10)}.csv`,
      columnKeys,
    })
  }, [gridApi, slug])

  /** Find next: scroll to the match and select its cell. */
  const revealMatch = useCallback(
    (m: Match) => {
      if (!gridApi || m.node.rowIndex == null) return
      gridApi.ensureNodeVisible(m.node, 'middle')
      gridApi.ensureColumnVisible(m.field.key)
      const cell = { rowIndex: m.node.rowIndex, colId: m.field.key }
      cells.setRange({ anchor: cell, end: cell })
      gridApi.flashCells({ rowNodes: [m.node], columns: [m.field.key] })
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [gridApi, cells.setRange]
  )

  const onGridReady = useCallback((params: GridReadyEvent) => {
    setGridApi(params.api)
  }, [])

  const autoSize = useCallback(() => {
    setTimeout(() => gridApi?.autoSizeAllColumns(), 50)
  }, [gridApi])

  // Each person's saved layouts; the last one used opens again (else widths fit the content)
  const savedViews = useSavedViews(gridApi, slug, view === 'table' && !itemsLoading, {
    groupBy,
    setGroupBy,
  })

  const cellClassRules = cells.cellClassRules
  const selection = cells.range
  const stats = useMemo(() => {
    if (!gridApi || !isMultiCell(selection)) return null
    const b = rangeBounds(gridApi, selection)
    if (!b) return null
    return rangeStats(gridApi, b, (colId) => {
      const f = itemType?.fields.find((x) => x.key === colId)
      return f?.data_type === 'unit_number' ? (f.config.unit ?? null) : null
    })
    // Values change under a fixed selection too
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [gridApi, selection, itemType, items])
  const [shownCount, setShownCount] = useState(0)

  // Conditional formatting: the table's shared colour rules
  const { data: formatRules } = useQuery({
    queryKey: ['formatRules', slug],
    queryFn: () => getFormatRules(slug!),
    enabled: !!slug,
  })
  const rules = useMemo(() => formatRules?.rules ?? [], [formatRules])
  // The draft's rules, for the formatting dialog (the grid colours stay live)
  const { data: designRules } = useQuery({
    queryKey: ['formatRules', slug, design],
    queryFn: () => getFormatRules(slug!, design),
    enabled: !!slug && !!design,
  })
  // Colours per row object, per rule set; a saved row is a new object, so it is worked out again
  const coloursOf = useMemo(() => {
    const cache = new WeakMap<object, RowColours>()
    return (api: GridApi, node: IRowNode): RowColours | null => {
      if (!node.data) return null
      let c = cache.get(node.data)
      if (!c) {
        c = rowColours(api, node, rules)
        cache.set(node.data, c)
      }
      return c
    }
  }, [rules])
  useEffect(() => {
    // Row classes (whole-row colours) are only read when a row is drawn
    gridApi?.redrawRows()
  }, [coloursOf, gridApi])
  const formatClassRules = useMemo(() => {
    const out: Record<string, (p: CellClassParams) => boolean> = {}
    for (const c of ['red', 'amber', 'green', 'blue', 'purple', 'grey']) {
      out[`fmt-${c}`] = (p) => coloursOf(p.api, p.node)?.cells.get(p.colDef.field ?? '') === c
    }
    return out
  }, [coloursOf])
  const getRowClass = useCallback(
    (p: RowClassParams) => {
      if (isGroupRow(p.data)) return 'group-row'
      const row = coloursOf(p.api, p.node)?.row
      return row ? `fmt-row-${row}` : undefined
    },
    [coloursOf]
  )

  // Subtotals per group, over the records that pass the column filters
  const subtotals = useRef<{
    totals: Map<string, Map<string, Subtotal>>
    counts: Map<string, number>
  }>({
    totals: new Map(),
    counts: new Map(),
  })
  const filterInstances = useRef<IFilter[]>([])
  const subtotalColumns = useMemo(
    () =>
      (itemType?.fields ?? [])
        .filter((f) => SUBTOTAL_TYPES.includes(f.data_type))
        .map((f) => f.key),
    [itemType]
  )
  const refreshSubtotals = useCallback(() => {
    if (!gridApi || !groupBy) return
    const passes = (node: IRowNode) =>
      filterInstances.current.every((f) => f.doesFilterPass({ node, data: node.data }))
    subtotals.current = computeSubtotals(gridApi, subtotalColumns, passes)
    const headers: IRowNode[] = []
    gridApi.forEachNode((n) => isGroupRow(n.data) && headers.push(n))
    gridApi.refreshCells({ rowNodes: headers, force: true })
  }, [gridApi, groupBy, subtotalColumns])
  const onFilterChanged = useCallback(async () => {
    if (!gridApi) return
    const model = gridApi.getFilterModel() ?? {}
    const found = await Promise.all(
      Object.keys(model).map((col) => gridApi.getColumnFilterInstance(col))
    )
    filterInstances.current = found.filter((f): f is IFilter => !!f)
    refreshSubtotals()
  }, [gridApi, refreshSubtotals])
  const toggleGroup = useCallback((key: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }, [])
  useEffect(() => {
    gridApi?.onFilterChanged()
  }, [collapsed, gridApi])
  // Stable callbacks: the grid re-filters and redraws when these change
  const groupByRef = useRef(groupBy)
  groupByRef.current = groupBy
  const collapsedRef = useRef(collapsed)
  collapsedRef.current = collapsed
  const postSortRows = useCallback((p: PostSortRowsParams) => {
    if (groupByRef.current) regroupAfterSort(p, groupOrder.current)
  }, [])
  const alwaysPassFilter = useCallback((node: IRowNode) => isGroupRow(node.data), [])
  const isExternalFilterPresent = useCallback(
    () => !!groupByRef.current && collapsedRef.current.size > 0,
    []
  )
  const doesExternalFilterPass = useCallback(
    (node: IRowNode) =>
      isGroupRow(node.data) ||
      !collapsedRef.current.has((node.data as { __groupKey?: string }).__groupKey ?? ''),
    []
  )

  const exportExcel = useCallback(() => {
    if (!gridApi || !itemType || !slug) return
    exportGridToExcel(gridApi, itemType, coloursOf, subtotals.current)
    toast.success('Exported to Excel', {
      description: 'Rows, columns, sorting and colours as shown in the grid.',
    })
  }, [gridApi, itemType, slug, coloursOf])

  const columnDefs = useMemo<ColDef[]>(() => {
    if (!itemType) return []

    const cols: ColDef[] = [
      {
        field: '_lock',
        headerName: '',
        headerTooltip: 'Locked records',
        pinned: 'left',
        width: 48,
        minWidth: 48,
        maxWidth: 48,
        flex: 0,
        cellStyle: { padding: 0, display: 'flex', alignItems: 'center', justifyContent: 'center' },
        sortable: false,
        filter: false,
        resizable: false,
        editable: false,
        cellRenderer: LockCellRenderer,
        cellRendererParams: { onInspect: handleInspect },
      },
      {
        field: 'item_code',
        headerName: fromWindchill ? 'Number' : itemType.id_mode === 'user' ? 'ID' : 'Code',
        pinned: 'left',
        width: fromWindchill ? 140 : 120,
        editable: false,
        cellRenderer: CodeCellRenderer,
      },
      {
        field: 'revision',
        headerName: 'Rev',
        pinned: 'left',
        width: 60,
        editable: false,
        // Windchill tables show Windchill's own revision as a column
        hide: !!fromWindchill,
        cellRenderer: RevisionCellRenderer,
      },
    ]

    // Add field columns
    for (const field of itemType.fields) {
      const col = createColumnDef(field, {
        itemTypes: allItemTypes,
        onSaveLinks: saveLinks,
        onEditRules: (f: FieldDefinition) => withDesignRef.current(() => setRulesField(f)),
      })
      // The name column is what people read first: don't squeeze it to "Pump mo..."
      if (field.key === itemType.label_field_key) {
        col.minWidth = Math.max(col.minWidth ?? 0, 220)
        col.flex = 2
      } else if (field.data_type === 'enum' || field.data_type === 'record_link') {
        col.minWidth = Math.max(col.minWidth ?? 0, 150)
      }
      col.cellClassRules = {
        ...cellClassRules,
        'paste-error': (params) =>
          cellErrors.has(`${(params.data as HydratedItem | undefined)?.id}:${field.key}`),
      }
      col.tooltipValueGetter = (params) =>
        cellErrors.get(`${(params.data as HydratedItem | undefined)?.id}:${field.key}`)
      cols.push(col)
    }

    // Who owns each record: its own owner, else the table's (shown muted)
    if (!fromWindchill) {
      cols.push({
        field: '_owner',
        headerName: 'Owner',
        width: 190,
        editable: false,
        valueGetter: (p) => (p.data as HydratedItem | undefined)?.owner?.name ?? '',
        cellRenderer: OwnerCellRenderer,
      })
    }

    // Add inspect button on the right
    cols.push({
      field: '_inspect',
      headerName: '',
      width: 50,
      pinned: 'right',
      sortable: false,
      filter: false,
      resizable: false,
      cellRenderer: InspectCellRenderer,
      cellRendererParams: { onInspect: handleInspect },
    })

    // The code and revision columns can be selected and copied too
    for (const col of cols) {
      col.cellClassRules = { ...formatClassRules, ...cellClassRules, ...(col.cellClassRules ?? {}) }
      // Group header rows: the label spans the left columns, number columns show subtotals
      const colId = col.field ?? ''
      const numeric = subtotalColumns.includes(colId)
      col.cellRendererSelector = (p) => {
        const g = isGroupRow(p.data) ? p.data.__group : null
        if (!g) return undefined
        if (colId === '_lock') {
          return {
            component: GroupLabelCell,
            params: {
              group: g,
              count: subtotals.current.counts.get(g.key) ?? 0,
              collapsed: collapsed.has(g.key),
              onToggle: toggleGroup,
            },
          }
        }
        if (numeric) {
          const field = itemType.fields.find((f) => f.key === colId)
          return {
            component: SubtotalCell,
            params: {
              total: subtotals.current.totals.get(g.key)?.get(colId) ?? null,
              unit: field?.config.unit ?? null,
            },
          }
        }
        return { component: EmptyCell }
      }
      const editable = col.editable
      col.editable = (p) =>
        !isGroupRow(p.data) &&
        (typeof editable === 'function'
          ? editable(p)
          : (editable ?? !isLocked(p.data?.lifecycle_state)))
      if (colId === '_lock') {
        col.colSpan = (p) => {
          if (!isGroupRow(p.data)) return 1
          // Span the lock, ID and revision columns while they stay pinned left
          const left = p.api.getDisplayedLeftColumns().map((c) => c.getColId())
          let n = 0
          for (const id of left) {
            if (['_lock', 'item_code', 'revision'].includes(id)) n++
            else break
          }
          return Math.max(n, 1)
        }
      }
    }

    return cols
  }, [
    itemType,
    fromWindchill,
    allItemTypes,
    handleInspect,
    saveLinks,
    cellErrors,
    cellClassRules,
    formatClassRules,
    subtotalColumns,
    collapsed,
    toggleGroup,
  ])

  const rowData = useMemo(() => {
    const only = issueKind && issueIds ? new Set(issueIds) : null
    const inBucket = chartBy && bucketIds ? new Set(bucketIds) : null
    return items
      .filter((item) => !only || only.has(item.id))
      .filter((item) => !inBucket || inBucket.has(item.id))
      .map((item) => ({
        ...item,
        ...item.properties,
        _links: item.links,
      }))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items, rowDataVersion, issueKind, issueIds, chartBy, bucketIds])

  // Grouped: a header row in front of each group's records
  const groupOrder = useRef<string[]>([])
  const gridRows = useMemo<GridRow[]>(() => {
    if (!groupBy || !itemType) return rowData
    const { rows, order } = groupRows(rowData, groupBy, itemType.fields)
    groupOrder.current = order
    return rows
  }, [rowData, groupBy, itemType])
  useEffect(() => {
    setTimeout(refreshSubtotals, 0)
  }, [gridRows, refreshSubtotals])

  const getRowId = useCallback((params: { data: GridRow }) => params.data.id, [])

  /** Records in the selected block of cells, or the focused row. */
  const selectedRecordIds = (): string[] => {
    if (!gridApi) return []
    const b = rangeOf()
    const focused = gridApi.getFocusedCell()
    const [top, bottom] = b
      ? [b.top, b.bottom]
      : focused
        ? [focused.rowIndex, focused.rowIndex]
        : [0, -1]
    const ids: string[] = []
    for (let i = top; i <= bottom; i++) {
      const data = gridApi.getDisplayedRowAtIndex(i)?.data
      if (data && !isGroupRow(data)) ids.push((data as HydratedItem).id)
    }
    return ids
  }

  /** Offer the filtered records too when a column filter or issue filter hides some. */
  const openBaseline = () => {
    let filteredIds: string[] | null = null
    if (gridApi) {
      const shown: string[] = []
      gridApi.forEachNodeAfterFilter(
        (node) => node.data && !isGroupRow(node.data) && shown.push(node.data.id)
      )
      if (shown.length > 0 && shown.length < items.length) filteredIds = shown
    }
    setBaselineScope({ filteredIds })
  }

  if (typeLoading || itemsLoading) {
    return (
      <div className="flex items-center justify-center h-full">
        <div className="animate-pulse text-muted-foreground">Loading...</div>
      </div>
    )
  }

  if (!itemType) {
    return (
      <div className="flex items-center justify-center h-full">
        <div className="text-muted-foreground">Table not found</div>
      </div>
    )
  }

  return (
    <div className="h-full flex flex-col">
      {/* Header */}
      <div className="px-4 py-3 border-b flex items-center justify-between gap-4 shrink-0">
        <div className="flex items-center gap-6 min-w-0">
          <div className="min-w-0">
            <h2 className="text-lg font-semibold">{itemType.name}</h2>
            {itemType.description && (
              <p className="text-sm text-muted-foreground truncate">{itemType.description}</p>
            )}
            <OwnerPicker
              value={
                tableOwner?.owner ? { kind: tableOwner.owner.kind, id: tableOwner.owner.id } : null
              }
              clearLabel="No table owner (each record's creator owns it)"
              onPick={(owner) => withDesign((draft) => changeTableOwner.mutate({ owner, draft }))}
            >
              <button
                type="button"
                className="text-xs text-muted-foreground hover:text-foreground flex items-center gap-1"
                title="The default owner of this table's records"
              >
                <UserRound className="h-3 w-3" />
                Owner: {tableOwner?.owner?.name ?? 'nobody set'}
                <ChevronDown className="h-3 w-3" />
              </button>
            </OwnerPicker>
          </div>
          <Tabs value={view} onValueChange={setView}>
            <TabsList>
              <TabsTrigger value="dashboard">
                <LayoutDashboard className="h-4 w-4 mr-1.5" />
                Dashboard
              </TabsTrigger>
              <TabsTrigger value="table">
                <Table2 className="h-4 w-4 mr-1.5" />
                Table
                <span className="ml-1.5 text-xs text-muted-foreground tabular-nums">
                  {items.length}
                </span>
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
        <div className={cn('flex gap-2 shrink-0', view !== 'table' && 'hidden')}>
          {!fromWindchill && (
            <Button variant="outline" size="sm" onClick={() => setImportOpen(true)}>
              <FileSpreadsheet className="h-4 w-4 mr-1" />
              Import
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={openBaseline}>
            <Camera className="h-4 w-4 mr-1" />
            Save baseline
          </Button>
          <Popover>
            <PopoverTrigger asChild>
              <Button variant="outline" size="sm">
                <Download className="h-4 w-4 mr-1" />
                Export
              </Button>
            </PopoverTrigger>
            <PopoverContent align="end" className="w-64 p-1">
              <button
                type="button"
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent text-sm"
                onClick={exportExcel}
              >
                Excel (.xlsx)
                <span className="block text-xs text-muted-foreground">
                  Keeps colours, groups, number formats and dates
                </span>
              </button>
              <button
                type="button"
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent text-sm"
                onClick={exportCsv}
              >
                CSV
                <span className="block text-xs text-muted-foreground">Plain values only</span>
              </button>
            </PopoverContent>
          </Popover>
          {!fromWindchill && (
            <>
              <Button
                variant="outline"
                size="sm"
                onClick={() => withDesign(() => setAddColumnOpen(true))}
              >
                <Plus className="h-4 w-4 mr-1" />
                Add Column
              </Button>
              <Button size="sm" onClick={handleAddRow}>
                <Plus className="h-4 w-4 mr-1" />
                Add Row
              </Button>
            </>
          )}
        </div>
      </div>

      {fromWindchill && (
        <div className="px-4 py-2 border-b bg-info/5 text-sm flex items-center gap-2 shrink-0">
          <WindchillMark />
          <span>
            Read from Windchill, which stays the master for these {WINDCHILL_NOUN[fromWindchill]}
            s. Change them in Windchill; the sync brings changes in and flags the records that refer
            to them.
          </span>
        </div>
      )}

      {view !== 'table' && (
        <div className="flex-1 min-h-0 overflow-auto">
          <DashboardView itemType={itemType} />
        </div>
      )}

      {view === 'table' && (
        <div className="px-4 pt-2 shrink-0">
          <DraftBar
            what="table design"
            draft={designType?.draft}
            openDraft={itemType.open_draft ?? undefined}
            onEdit={() => openDesign.mutate()}
            editing={openDesign.isPending}
            onLeave={() => setDesign(null)}
            invalidate={refreshDesign}
            draftNote="Add columns, change rules, formatting or the owner: they collect here. The grid keeps showing live data until the draft is approved."
          />
        </div>
      )}

      {/* Spreadsheet tools: undo, saved views, columns */}
      {view === 'table' && (
        <div className="px-4 py-1.5 border-b flex items-center gap-2 shrink-0">
          <div className="flex">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="outline"
                  size="sm"
                  className="rounded-r-none"
                  aria-label="Undo"
                  disabled={!history.undoLabel}
                  onClick={() => history.undo()}
                >
                  <Undo2 className="h-4 w-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>
                {history.undoLabel ? `Undo: ${history.undoLabel}` : 'Nothing to undo'} (Ctrl+Z)
              </TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="outline"
                  size="sm"
                  className="rounded-l-none border-l-0"
                  aria-label="Redo"
                  disabled={!history.redoLabel}
                  onClick={() => history.redo()}
                >
                  <Redo2 className="h-4 w-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>
                {history.redoLabel ? `Redo: ${history.redoLabel}` : 'Nothing to redo'} (Ctrl+Y)
              </TooltipContent>
            </Tooltip>
          </div>
          <ViewsMenu views={savedViews} />
          <ColumnsMenu api={gridApi} onAutoSize={autoSize} />
          <label className="flex items-center gap-1.5 text-sm text-muted-foreground">
            Group by
            <select
              aria-label="Group by"
              className="h-8 rounded-md border border-input bg-transparent px-2 text-sm text-foreground"
              value={groupBy ?? ''}
              onChange={(e) => {
                setGroupBy(e.target.value || null)
                savedViews.markDirty()
              }}
            >
              <option value="">None</option>
              <option value={LIFECYCLE_GROUP}>Lifecycle state</option>
              {groupableFields(itemType.fields).map((f) => (
                <option key={f.key} value={f.key}>
                  {f.name}
                </option>
              ))}
            </select>
          </label>
          {groupBy && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() =>
                setCollapsed(collapsed.size > 0 ? new Set() : new Set(groupOrder.current))
              }
            >
              {collapsed.size > 0 ? 'Expand all' : 'Collapse all'}
            </Button>
          )}
          <Button
            variant="outline"
            size="sm"
            onClick={() => withDesign(() => setFormattingOpen(true))}
          >
            <Paintbrush className="h-4 w-4 mr-1" />
            Formatting
            {rules.length > 0 && (
              <span className="ml-1 text-xs text-muted-foreground">({rules.length})</span>
            )}
          </Button>
          <Button variant="outline" size="sm" onClick={() => setFindOpen('replace')}>
            <Search className="h-4 w-4 mr-1" />
            Find
          </Button>
          {!fromWindchill && (
            <OwnerPicker
              value={null}
              clearLabel="Table owner (remove the records' own owner)"
              onPick={(owner) => {
                const ids = selectedRecordIds()
                if (ids.length === 0) {
                  toast.info('Select the rows to give an owner first')
                  return
                }
                changeRecordOwner.mutate({ ids, owner })
              }}
            >
              <Button variant="outline" size="sm" title="Owner of the selected rows">
                <UserRound className="h-4 w-4 mr-1" />
                Set owner
              </Button>
            </OwnerPicker>
          )}
          <p className="ml-auto text-xs text-muted-foreground hidden 2xl:block">
            Drag to select · drag the corner square to fill · Ctrl+Z undoes · Ctrl+F finds
          </p>
        </div>
      )}

      {view === 'table' && issueKind && (
        <div className="px-4 py-2 border-b bg-warning/10 text-sm flex items-center gap-2 shrink-0">
          <Filter className="h-4 w-4 text-warning" />
          <span>
            {issueIds?.length === 0
              ? 'All fixed: no records left with '
              : `Showing ${issueIds?.length ?? '…'} record${issueIds?.length === 1 ? '' : 's'} with `}
            {issueKind === 'any'
              ? 'any data quality issue'
              : ISSUE_LABELS[issueKind]?.toLowerCase()}
            {issueField && (
              <>
                {' '}
                in{' '}
                <span className="font-medium">
                  {itemType.fields.find((f) => f.key === issueField)?.name ?? issueField}
                </span>
              </>
            )}
          </span>
          <Button variant="ghost" size="sm" className="ml-auto h-7" onClick={clearIssueFilter}>
            <X className="h-3 w-3 mr-1" />
            Show all records
          </Button>
        </div>
      )}

      {view === 'table' && chartBy && (
        <div className="px-4 py-2 border-b bg-info/10 text-sm flex items-center gap-2 shrink-0">
          <Filter className="h-4 w-4 text-info" />
          <span>
            {`Showing ${bucketIds?.length ?? '…'} record${bucketIds?.length === 1 ? '' : 's'} from the chart: `}
            <span className="font-medium">{chartLabel ?? ''}</span>
            {(chartSel?.filters?.length ?? 0) > 0 && (
              <span className="text-muted-foreground">
                {` (with ${chartSel!.filters!.length} filter${chartSel!.filters!.length === 1 ? '' : 's'})`}
              </span>
            )}
          </span>
          <Button variant="ghost" size="sm" className="ml-auto h-7" onClick={clearChartFilter}>
            <X className="h-3 w-3 mr-1" />
            Show all records
          </Button>
        </div>
      )}

      {/* Grid - fills remaining space. Select, copy, paste, fill and clear blocks like Excel. */}
      <div
        className={cn('excel-grid flex-1 min-h-0', view !== 'table' && 'hidden')}
        onPaste={handlePaste}
        {...cells.handlers}
        onKeyDown={(e) => {
          // Ctrl+F finds and Ctrl+H replaces while the grid has the keyboard
          const key = e.key.toLowerCase()
          if ((e.ctrlKey || e.metaKey) && (key === 'f' || key === 'h')) {
            const target = e.target as HTMLElement
            if (!target.closest('input, textarea')) {
              e.preventDefault()
              setFindOpen(key === 'h' ? 'replace' : 'find')
              return
            }
          }
          cells.handlers.onKeyDown(e)
        }}
      >
        <AgGridReact
          theme={darkTheme}
          columnDefs={columnDefs}
          rowData={gridRows}
          getRowId={getRowId}
          getRowClass={getRowClass}
          onFilterChanged={onFilterChanged}
          // Grouping: headers stay put through sorts and filters; collapsed groups hide their records
          postSortRows={postSortRows}
          alwaysPassFilter={alwaysPassFilter}
          isExternalFilterPresent={isExternalFilterPresent}
          doesExternalFilterPass={doesExternalFilterPass}
          onGridReady={onGridReady}
          onCellValueChanged={handleCellValueChanged}
          onCellFocused={cells.onCellFocused}
          onModelUpdated={(e) => {
            let n = 0
            e.api.forEachNodeAfterFilter((node) => {
              if (!isGroupRow(node.data)) n++
            })
            setShownCount(n)
          }}
          // Excel keys: Enter moves down (F2 or typing edits), Tab moves right
          enterNavigatesVertically={true}
          enterNavigatesVerticallyAfterEdit={true}
          defaultColDef={{
            sortable: true,
            filter: true,
            resizable: true,
            // Only Drafts are editable; In Review, Released and Obsolete are locked.
            editable: (params) =>
              !isLocked((params.data as HydratedItem | undefined)?.lifecycle_state),
            flex: 1,
            minWidth: 100,
            suppressKeyboardEvent: suppressExcelKeys,
          }}
          animateRows={true}
          rowSelection={{ mode: 'singleRow', checkboxes: false, enableClickSelection: true }}
          suppressCellFocus={false}
        />
      </div>
      {view === 'table' && <StatusBar shown={shownCount} total={rowData.length} stats={stats} />}

      {/* Add Column Dialog */}
      <AddColumnDialog
        open={addColumnOpen}
        onOpenChange={setAddColumnOpen}
        itemType={designType ?? itemType}
        design={myDesign ?? design}
      />

      {/* Edit an existing column's rules */}
      <AddColumnDialog
        open={!!rulesField}
        onOpenChange={(open) => !open && setRulesField(null)}
        itemType={designType ?? itemType}
        field={(rulesField && designType?.fields.find((f) => f.id === rulesField.id)) ?? rulesField}
        design={myDesign ?? design}
      />

      {/* Tables using the team's own IDs ask for the ID first */}
      <NewRecordDialog
        open={newRecordOpen}
        onOpenChange={setNewRecordOpen}
        itemType={itemType}
        onCreate={(code) => createMutation.mutateAsync(code)}
      />

      <ImportDialog
        key={itemType.slug}
        open={importOpen}
        onOpenChange={setImportOpen}
        itemType={itemType}
      />

      <FormattingDialog
        open={formattingOpen}
        onOpenChange={setFormattingOpen}
        itemType={designType ?? itemType}
        rules={designRules?.rules ?? rules}
        design={myDesign ?? design}
      />

      <FindReplaceDialog
        open={!!findOpen}
        onOpenChange={(o) => !o && setFindOpen(null)}
        startInReplace={findOpen === 'replace'}
        api={gridApi}
        fields={itemType.fields}
        onReplace={writeCells}
        onReveal={revealMatch}
      />

      <SaveBaselineDialog
        open={!!baselineScope}
        onOpenChange={(open) => !open && setBaselineScope(null)}
        typeSlug={itemType.slug}
        filteredIds={baselineScope?.filteredIds ?? null}
      />

      {/* Record Inspector */}
      <RecordInspectorSheet itemId={selectedItemId} onClose={handleCloseInspector} />
    </div>
  )
}
