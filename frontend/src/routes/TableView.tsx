import { useState, useEffect, useMemo, useCallback, useRef } from 'react'
import { useParams, useSearchParams } from 'react-router-dom'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { AgGridReact } from 'ag-grid-react'
import type { ColDef, CellValueChangedEvent, GridReadyEvent, GridApi } from 'ag-grid-community'
import { themeQuartz } from 'ag-grid-community'
import { toast } from 'sonner'
import { Eye, Plus, AlertTriangle, Link, Lock } from 'lucide-react'
import { getItemType, listItems, createItem, updateItem } from '@/api/client'
import type { HydratedItem, FieldDefinition, HydratedLink } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { AddColumnDialog } from '@/components/dialogs/AddColumnDialog'
import { RecordInspectorSheet } from '@/components/dialogs/RecordInspectorSheet'
import { cn, stringToColor } from '@/lib/utils'
import { isLocked, lifecycleLabel, lockReason } from '@/lib/lifecycle'
import { notifySaveRefused } from '@/lib/editConflict'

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
  const queryClient = useQueryClient()

  const [addColumnOpen, setAddColumnOpen] = useState(false)
  const [gridApi, setGridApi] = useState<GridApi | null>(null)

  const { data: itemType, isLoading: typeLoading } = useQuery({
    queryKey: ['itemType', slug],
    queryFn: () => getItemType(slug!),
    enabled: !!slug,
  })

  const { data: items = [], isLoading: itemsLoading } = useQuery({
    queryKey: ['items', slug],
    queryFn: () => listItems(slug!),
    enabled: !!slug,
  })

  // Grid edits to one row run one at a time, each sending the updated_at the
  // previous save returned, so quick consecutive edits never conflict with each other.
  const rowSaveQueue = useRef(new Map<string, Promise<void>>())
  const savedUpdatedAt = useRef(new Map<string, string>())

  const reloadItems = useCallback(() => {
    queryClient.invalidateQueries({ queryKey: ['items', slug] })
    queryClient.invalidateQueries({ queryKey: ['item'] })
  }, [queryClient, slug])

  const saveRowEdit = useCallback(
    (id: string, properties: Record<string, unknown>) => {
      const run = async () => {
        // Latest known updated_at: from our last save, else from the loaded rows
        // (read by id, so a user column named updated_at can't shadow it).
        const rows = queryClient.getQueryData<HydratedItem[]>(['items', slug])
        const expected =
          savedUpdatedAt.current.get(id) ?? rows?.find((row) => row.id === id)?.updated_at
        if (!expected) return
        try {
          const updated = await updateItem(id, { properties, expected_updated_at: expected })
          savedUpdatedAt.current.set(id, updated.updated_at)
          queryClient.setQueryData<HydratedItem[]>(['items', slug], (old) =>
            old?.map((row) => (row.id === updated.id ? updated : row))
          )
          queryClient.invalidateQueries({ queryKey: ['items', slug] })
          queryClient.invalidateQueries({ queryKey: ['item', updated.id] })
        } catch (error) {
          savedUpdatedAt.current.delete(id)
          if (!notifySaveRefused(error, reloadItems)) {
            toast.error((error as Error).message)
          }
          // Put the grid back to the saved values; nothing unsaved stays on screen
          reloadItems()
        }
      }
      const previous = rowSaveQueue.current.get(id) ?? Promise.resolve()
      const next = previous.then(run)
      rowSaveQueue.current.set(id, next)
      next.finally(() => {
        if (rowSaveQueue.current.get(id) === next) {
          rowSaveQueue.current.delete(id)
          savedUpdatedAt.current.delete(id)
        }
      })
    },
    [queryClient, slug, reloadItems]
  )

  const createMutation = useMutation({
    mutationFn: () => createItem(slug!, {}),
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
              (f) => f.data_type !== 'record_link' && f.data_type !== 'lookup'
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
      toast.error(error.message)
    },
  })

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

      saveRowEdit((data as HydratedItem).id, { [fieldKey]: formattedValue })
    },
    [itemType, saveRowEdit]
  )

  const handleInspect = useCallback(
    (itemId: string) => {
      setSearchParams({ item: itemId })
    },
    [setSearchParams]
  )

  const handleCloseInspector = useCallback(() => {
    setSearchParams({})
  }, [setSearchParams])

  const onGridReady = useCallback((params: GridReadyEvent) => {
    setGridApi(params.api)
  }, [])

  // Auto-size columns on data change
  useEffect(() => {
    if (gridApi && items.length > 0) {
      setTimeout(() => {
        gridApi.autoSizeAllColumns()
      }, 100)
    }
  }, [gridApi, items])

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
        headerName: 'Code',
        pinned: 'left',
        width: 100,
        editable: false,
        cellRenderer: CodeCellRenderer,
      },
      {
        field: 'revision',
        headerName: 'Rev',
        pinned: 'left',
        width: 60,
        editable: false,
        cellRenderer: RevisionCellRenderer,
      },
    ]

    // Add field columns
    for (const field of itemType.fields) {
      cols.push(createColumnDef(field))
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

    return cols
  }, [itemType, handleInspect])

  const rowData = useMemo(() => {
    return items.map((item) => ({
      ...item,
      ...item.properties,
      _links: item.links,
    }))
  }, [items])

  const getRowId = useCallback((params: { data: HydratedItem }) => params.data.id, [])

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
      <div className="px-4 py-3 border-b flex items-center justify-between shrink-0">
        <div>
          <h2 className="text-lg font-semibold">{itemType.name}</h2>
          {itemType.description && (
            <p className="text-sm text-muted-foreground">{itemType.description}</p>
          )}
        </div>
        <div className="flex gap-2">
          <Button variant="outline" size="sm" onClick={() => setAddColumnOpen(true)}>
            <Plus className="h-4 w-4 mr-1" />
            Add Column
          </Button>
          <Button size="sm" onClick={() => createMutation.mutate()}>
            <Plus className="h-4 w-4 mr-1" />
            Add Row
          </Button>
        </div>
      </div>

      {/* Grid - fills remaining space */}
      <div className="flex-1 min-h-0">
        <AgGridReact
          theme={darkTheme}
          columnDefs={columnDefs}
          rowData={rowData}
          getRowId={getRowId}
          onGridReady={onGridReady}
          onCellValueChanged={handleCellValueChanged}
          defaultColDef={{
            sortable: true,
            filter: true,
            resizable: true,
            // Only Drafts are editable; In Review, Released and Obsolete are locked.
            editable: (params) => !isLocked((params.data as HydratedItem | undefined)?.lifecycle_state),
            flex: 1,
            minWidth: 100,
          }}
          animateRows={true}
          rowSelection="single"
          suppressCellFocus={false}
        />
      </div>

      {/* Add Column Dialog */}
      <AddColumnDialog
        open={addColumnOpen}
        onOpenChange={setAddColumnOpen}
        itemType={itemType}
      />

      {/* Record Inspector */}
      <RecordInspectorSheet
        itemId={selectedItemId}
        onClose={handleCloseInspector}
      />
    </div>
  )
}

function createColumnDef(field: FieldDefinition): ColDef {
  const base: ColDef = {
    field: field.key,
    headerName: field.name,
  }

  switch (field.data_type) {
    case 'text':
      return { ...base, cellEditor: 'agTextCellEditor' }

    case 'number':
      return {
        ...base,
        cellEditor: 'agNumberCellEditor',
        valueFormatter: (params) => (params.value != null ? String(params.value) : ''),
      }

    case 'boolean':
      return {
        ...base,
        cellRenderer: 'agCheckboxCellRenderer',
        cellEditor: 'agCheckboxCellEditor',
      }

    case 'enum':
      return {
        ...base,
        cellEditor: 'agSelectCellEditor',
        cellEditorParams: { values: field.config.options || [] },
        cellRenderer: EnumCellRenderer,
      }

    case 'unit_number':
      return {
        ...base,
        cellEditor: 'agNumberCellEditor',
        valueGetter: (params) => {
          const val = params.data?.[field.key]
          return val?.value ?? val
        },
        valueSetter: (params) => {
          params.data[field.key] = { value: params.newValue, unit: field.config.unit }
          return true
        },
        cellRenderer: UnitNumberCellRenderer,
        cellRendererParams: { unit: field.config.unit },
      }

    case 'record_link':
      return {
        ...base,
        editable: false, // Links edited via inspector
        cellRenderer: RecordLinkCellRenderer,
        cellRendererParams: { fieldKey: field.key, displayFieldKey: field.config.display_field_key },
        headerName: `${field.name} / ${field.config.display_field_key || 'id'}`,
      }

    default:
      return base
  }
}

// Cell Renderers

function InspectCellRenderer(props: { data: HydratedItem; onInspect: (id: string) => void }) {
  return (
    <button
      className="p-1 hover:bg-accent rounded"
      onClick={() => props.onInspect(props.data.id)}
      title="View details"
    >
      <Eye className="h-4 w-4" />
    </button>
  )
}

/** Lock icon for In Review/Released/Obsolete rows; click opens the record, where Revise lives. */
function LockCellRenderer(props: { data?: HydratedItem; onInspect: (id: string) => void }) {
  const state = props.data?.lifecycle_state
  if (!props.data || !isLocked(state)) return null
  const id = props.data.id
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          className="p-1 hover:bg-accent rounded text-muted-foreground"
          onClick={() => props.onInspect(id)}
          aria-label={lockReason(state)}
        >
          <Lock className="h-4 w-4" />
        </button>
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">
        <div>{lockReason(state)}</div>
        {state === 'Released' && (
          <div className="text-muted-foreground mt-1">Click to open it and use Create new revision.</div>
        )}
      </TooltipContent>
    </Tooltip>
  )
}

function CodeCellRenderer(props: { value: string }) {
  return <span className="font-mono text-sm">{props.value}</span>
}

function RevisionCellRenderer(props: { value: string; data?: HydratedItem }) {
  const state = props.data?.lifecycle_state
  if (state && state !== 'Draft') {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge
            variant={state === 'Released' ? 'success' : state === 'InReview' ? 'warning' : 'secondary'}
            className="gap-1"
          >
            <Lock className="h-3 w-3" />
            {props.value}
          </Badge>
        </TooltipTrigger>
        <TooltipContent>{lifecycleLabel(state)}</TooltipContent>
      </Tooltip>
    )
  }
  return <Badge variant="outline">{props.value}</Badge>
}

function EnumCellRenderer(props: { value: string }) {
  if (!props.value) return null
  const color = stringToColor(props.value)
  return (
    <Badge style={{ backgroundColor: color, color: '#fff' }} className="border-0">
      {props.value}
    </Badge>
  )
}

function UnitNumberCellRenderer(props: { value: number | { value: number; unit: string }; unit: string }) {
  const val = typeof props.value === 'object' ? props.value?.value : props.value
  const unit = typeof props.value === 'object' ? props.value?.unit : props.unit
  if (val == null) return null
  return (
    <span className="text-right tabular-nums">
      {val} <span className="text-muted-foreground">{unit}</span>
    </span>
  )
}

function RecordLinkCellRenderer(props: { data: { _links: Record<string, HydratedLink> }; fieldKey: string }) {
  const link = props.data._links?.[props.fieldKey]
  if (!link) return <span className="text-muted-foreground italic">-</span>

  // Format display value
  const displayValue = link.display_value != null ? String(link.display_value) : link.target_label

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div
          className={cn(
            'inline-flex items-center gap-1 px-2 py-0.5 rounded text-sm cursor-pointer',
            'hover:bg-secondary/80',
            link.is_suspect && 'ring-2 ring-warning'
          )}
        >
          <Link className="h-3 w-3 text-muted-foreground" />
          {link.is_suspect && <AlertTriangle className="h-3 w-3 text-warning" />}
          <span className="truncate max-w-[200px]">{displayValue}</span>
        </div>
      </TooltipTrigger>
      <TooltipContent>
        <div className="text-xs">
          <div>{link.target_item_code} Rev {link.target_revision}</div>
          {link.is_suspect && <div className="text-warning mt-1">Suspect link - review required</div>}
          {link.pinned_target_revision && (
            <div className="text-muted-foreground mt-1">
              Pinned to Rev {link.pinned_target_revision}
            </div>
          )}
        </div>
      </TooltipContent>
    </Tooltip>
  )
}
