import { useEffect, useRef, useState } from 'react'
import type { CustomCellEditorProps } from 'ag-grid-react'
import type { FieldDefinition, HydratedItem, LinkValue } from '@/api/types'
import { Button } from '@/components/ui/button'
import { linkList, pickedFromLink, type PickedRecord } from '@/lib/links'
import { LinkPicker } from './LinkPicker'

export interface LinkCellEditorParams {
  field: FieldDefinition
  targetSlug: string
  targetName?: string
  /** Saves the link change for the row (queued with the row's other edits). */
  onSaveLinks: (itemId: string, fieldKey: string, value: LinkValue) => void
}

/**
 * Popup grid editor for record_link cells. Single fields save as soon as a
 * record is picked. Multi fields keep the list open; changes save on Done or
 * when the editor closes, and Escape discards them.
 */
export function LinkCellEditor(props: CustomCellEditorProps & LinkCellEditorParams) {
  const { field, targetSlug, targetName, onSaveLinks, stopEditing } = props
  const item = props.data as HydratedItem
  const multiple = !!field.config.allow_multiple
  const [selected, setSelected] = useState<PickedRecord[]>(() =>
    linkList(item.links?.[field.key]).map(pickedFromLink)
  )

  const latest = useRef(selected)
  const dirty = useRef(false)
  const cancelled = useRef(false)

  const save = (records: PickedRecord[]) => {
    dirty.current = false
    const value: LinkValue = multiple ? records.map((r) => r.id) : (records[0]?.id ?? null)
    onSaveLinks(item.id, field.key, value)
  }

  // Multi fields: closing the popup (click away, Tab) keeps the changes
  useEffect(() => {
    return () => {
      if (dirty.current && !cancelled.current) save(latest.current)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const handleChange = (records: PickedRecord[]) => {
    latest.current = records
    setSelected(records)
    if (multiple) {
      dirty.current = true
    } else {
      save(records)
      stopEditing()
    }
  }

  return (
    <div
      className="w-[360px] bg-popover p-2 rounded-md shadow-lg border"
      onKeyDownCapture={(e) => {
        if (e.key === 'Escape') cancelled.current = true
      }}
    >
      <LinkPicker
        targetSlug={targetSlug}
        targetName={targetName}
        multiple={multiple}
        selected={selected}
        onChange={handleChange}
        autoFocus
      />
      {multiple && (
        <div className="flex justify-end gap-2 pt-2">
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              cancelled.current = true
              stopEditing(true)
            }}
          >
            Cancel
          </Button>
          <Button
            size="sm"
            onClick={() => {
              if (dirty.current) save(latest.current)
              stopEditing()
            }}
          >
            Done
          </Button>
        </div>
      )}
    </div>
  )
}
