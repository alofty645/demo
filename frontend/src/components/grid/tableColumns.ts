/** Column definitions for the table grid (TableView). */
import type { ColDef } from 'ag-grid-community'
import type { HydratedItem, FieldDefinition, ItemTypeWithFields, LinkValue } from '@/api/types'
import { formatDate, formatNumber } from '@/lib/dashboard'
import { suppressExcelKeys } from '@/components/grid/useCellRange'
import { LinkCellEditor } from '@/components/grid/LinkCellEditor'
import { LinkCellRenderer } from '@/components/grid/LinkCellRenderer'
import { linkList, linkText } from '@/lib/links'
import { windchillKind } from '@/lib/windchill'

import {
  ColumnHeader,
  EnumCellRenderer,
  UnitNumberCellRenderer,
} from '@/components/grid/tableCells'

export interface ColumnContext {
  itemTypes: ItemTypeWithFields[]
  onSaveLinks: (itemId: string, fieldKey: string, value: LinkValue) => void
  onEditRules: (field: FieldDefinition) => void
}

/** Keys the grid hands to the link picker instead of moving between cells. */
const PICKER_KEYS = ['Enter', 'ArrowUp', 'ArrowDown', 'Home', 'End']

export function createColumnDef(field: FieldDefinition, ctx: ColumnContext): ColDef {
  const base: ColDef = {
    field: field.key,
    headerName: field.name,
    headerComponentParams: {
      innerHeaderComponent: ColumnHeader,
      innerHeaderComponentParams: { field, onEditRules: ctx.onEditRules },
    },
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

    case 'date':
      return {
        ...base,
        cellEditor: 'agDateStringCellEditor',
        cellDataType: 'dateString',
        filter: 'agDateColumnFilter',
        filterParams: {
          // Values are ISO date strings
          comparator: (filterDate: Date, cell: string | null) => {
            if (!cell) return -1
            const d = new Date(`${cell}T00:00:00`)
            return d < filterDate ? -1 : d > filterDate ? 1 : 0
          },
        },
        valueFormatter: (params) => (params.value ? formatDate(params.value) : ''),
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

    case 'record_link': {
      const target = ctx.itemTypes.find((t) => t.id === field.config.target_item_type_id)
      return {
        ...base,
        // Windchill chips carry a tag, the number, the name and a link out
        ...(windchillKind(target) ? { minWidth: 260 } : {}),
        // Text used for sorting and filtering: the linked records' display values
        valueGetter: (params) =>
          linkList((params.data as HydratedItem | undefined)?.links?.[field.key])
            .map(linkText)
            .join(', '),
        cellRenderer: LinkCellRenderer,
        cellRendererParams: { fieldKey: field.key },
        cellEditor: LinkCellEditor,
        cellEditorPopup: true,
        cellEditorParams: {
          field,
          targetSlug: target?.slug,
          targetName: target?.name,
          onSaveLinks: ctx.onSaveLinks,
        },
        suppressKeyboardEvent: (params) =>
          (params.editing && PICKER_KEYS.includes(params.event.key)) || suppressExcelKeys(params),
      }
    }

    case 'lookup':
    case 'formula':
      return {
        ...base,
        minWidth: 150,
        headerTooltip: field.name,
        editable: false,
        // Numbers stay numbers (for sorting, sums and formatting rules); the unit is display only
        valueGetter: (params) => {
          const v = (params.data as HydratedItem | undefined)?.lookups?.[field.key]
          if (v == null) return ''
          if (typeof v === 'object' && 'value' in (v as object)) {
            return (v as { value: number }).value
          }
          return typeof v === 'number' ? v : String(v)
        },
        valueFormatter: (params) => {
          if (typeof params.value !== 'number') return String(params.value ?? '')
          const v = (params.data as HydratedItem | undefined)?.lookups?.[field.key]
          const unit =
            v && typeof v === 'object' && 'unit' in (v as object)
              ? (v as { unit?: string }).unit
              : undefined
          return `${formatNumber(params.value)} ${unit ?? ''}`.trim()
        },
        cellClass: 'text-muted-foreground',
      }

    default:
      return base
  }
}

// Cell Renderers
