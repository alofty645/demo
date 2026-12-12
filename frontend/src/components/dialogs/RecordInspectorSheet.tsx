import { useState, useEffect } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { AlertTriangle, Link as LinkIcon, History, CheckCircle } from 'lucide-react'
import {
  getItem,
  getItemGraph,
  getItemAudit,
  updateItem,
  clearSuspect,
  listItems,
} from '@/api/client'
import type { FieldDefinition, HydratedLink, UpdateItem } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Badge } from '@/components/ui/badge'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Separator } from '@/components/ui/separator'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { formatDate, cn, stringToColor } from '@/lib/utils'

interface RecordInspectorSheetProps {
  itemId: string | null
  onClose: () => void
}

export function RecordInspectorSheet({ itemId, onClose }: RecordInspectorSheetProps) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [pendingChanges, setPendingChanges] = useState<Record<string, unknown>>({})
  const [pendingLinks, setPendingLinks] = useState<Record<string, string | null>>({})

  const { data: item, isLoading } = useQuery({
    queryKey: ['item', itemId],
    queryFn: () => getItem(itemId!),
    enabled: !!itemId,
  })

  const { data: graph } = useQuery({
    queryKey: ['itemGraph', itemId],
    queryFn: () => getItemGraph(itemId!),
    enabled: !!itemId,
  })

  const { data: audit = [] } = useQuery({
    queryKey: ['itemAudit', itemId],
    queryFn: () => getItemAudit(itemId!),
    enabled: !!itemId,
  })

  // Reset pending changes when item changes
  useEffect(() => {
    setPendingChanges({})
    setPendingLinks({})
  }, [itemId])

  const updateMutation = useMutation({
    mutationFn: (data: UpdateItem) => updateItem(itemId!, data),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['item', itemId] })
      queryClient.invalidateQueries({ queryKey: ['items'] })
      queryClient.invalidateQueries({ queryKey: ['itemGraph', itemId] })
      queryClient.invalidateQueries({ queryKey: ['itemAudit', itemId] })
      setPendingChanges({})
      setPendingLinks({})
      toast.success('Item updated - new revision created')
    },
    onError: (error: Error) => {
      toast.error(error.message)
    },
  })

  const clearSuspectMutation = useMutation({
    mutationFn: (linkId: string) => clearSuspect(linkId),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['item', itemId] })
      queryClient.invalidateQueries({ queryKey: ['items'] })
      queryClient.invalidateQueries({ queryKey: ['itemGraph', itemId] })
      toast.success('Suspect flag cleared')
    },
    onError: (error: Error) => {
      toast.error(error.message)
    },
  })

  const handleSave = () => {
    const data: UpdateItem = {}
    if (Object.keys(pendingChanges).length > 0) {
      data.properties = pendingChanges
    }
    if (Object.keys(pendingLinks).length > 0) {
      data.links = pendingLinks
    }
    if (Object.keys(data).length > 0) {
      updateMutation.mutate(data)
    }
  }

  const handleFieldChange = (key: string, value: unknown) => {
    setPendingChanges((prev) => ({ ...prev, [key]: value }))
  }

  const handleLinkChange = (key: string, value: string | null) => {
    setPendingLinks((prev) => ({ ...prev, [key]: value }))
  }

  const hasSuspectLinks = graph?.outbound.some((l) => l.is_suspect) ?? false
  const hasChanges = Object.keys(pendingChanges).length > 0 || Object.keys(pendingLinks).length > 0

  if (!itemId) return null

  return (
    <Sheet open={!!itemId} onOpenChange={(open) => !open && onClose()}>
      <SheetContent className="w-full sm:max-w-lg overflow-hidden flex flex-col">
        {isLoading ? (
          <div className="flex items-center justify-center h-full">
            <div className="animate-pulse">Loading...</div>
          </div>
        ) : !item ? (
          <div className="flex items-center justify-center h-full">
            <div className="text-muted-foreground">Item not found</div>
          </div>
        ) : (
          <>
            <SheetHeader>
              <div className="flex items-center gap-2">
                <SheetTitle className="font-mono">{item.item_code}</SheetTitle>
                <Select
                  value={item.id}
                  onValueChange={(newId) => navigate(`/t/${item.item_type.slug}?item=${newId}`)}
                >
                  <SelectTrigger className="w-20 h-7">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {item.revisions.map((rev) => (
                      <SelectItem key={rev.id} value={rev.id}>
                        Rev {rev.revision}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <SheetDescription>
                {item.label}
              </SheetDescription>
            </SheetHeader>

            <Tabs defaultValue="details" className="flex-1 flex flex-col overflow-hidden">
              <TabsList className="w-full">
                <TabsTrigger value="details" className="flex-1">
                  Details
                </TabsTrigger>
                <TabsTrigger value="links" className="flex-1">
                  <LinkIcon className="h-4 w-4 mr-1" />
                  Links
                </TabsTrigger>
                <TabsTrigger value="audit" className="flex-1">
                  <History className="h-4 w-4 mr-1" />
                  Audit
                </TabsTrigger>
              </TabsList>

              <TabsContent value="details" className="flex-1 overflow-hidden">
                <ScrollArea className="h-full pr-4">
                  <div className="space-y-4 py-4">
                    {/* Suspect links warning */}
                    {hasSuspectLinks && (
                      <div className="p-3 rounded-md bg-warning/10 border border-warning/20">
                        <div className="flex items-center gap-2 text-warning mb-2">
                          <AlertTriangle className="h-4 w-4" />
                          <span className="font-medium">Suspect Links</span>
                        </div>
                        <p className="text-sm text-muted-foreground mb-2">
                          Some linked items have been revised. Review and clear if the changes are acceptable.
                        </p>
                        {graph?.outbound
                          .filter((l) => l.is_suspect)
                          .map((link) => (
                            <div
                              key={link.link_id}
                              className="flex items-center justify-between py-1"
                            >
                              <span className="text-sm font-mono">{link.target_item_code}</span>
                              <Button
                                variant="outline"
                                size="sm"
                                onClick={() => clearSuspectMutation.mutate(link.link_id)}
                              >
                                <CheckCircle className="h-3 w-3 mr-1" />
                                Clear
                              </Button>
                            </div>
                          ))}
                      </div>
                    )}

                    {/* Item fields */}
                    <FieldEditor
                      item={item}
                      pendingChanges={pendingChanges}
                      pendingLinks={pendingLinks}
                      onFieldChange={handleFieldChange}
                      onLinkChange={handleLinkChange}
                    />

                    <Separator />

                    {/* Actions */}
                    <div className="space-y-2">
                      {hasChanges && (
                        <Button className="w-full" onClick={handleSave} disabled={updateMutation.isPending}>
                          {updateMutation.isPending ? 'Saving...' : 'Save Changes'}
                        </Button>
                      )}
                    </div>

                    <div className="text-xs text-muted-foreground">
                      <div>Created: {formatDate(item.created_at)}</div>
                      <div>Updated: {formatDate(item.updated_at)}</div>
                    </div>
                  </div>
                </ScrollArea>
              </TabsContent>

              <TabsContent value="links" className="flex-1 overflow-hidden">
                <ScrollArea className="h-full pr-4">
                  <div className="space-y-4 py-4">
                    <div>
                      <h4 className="font-medium mb-2">Outbound Links</h4>
                      {graph?.outbound.length === 0 ? (
                        <p className="text-sm text-muted-foreground">No outbound links</p>
                      ) : (
                        <div className="space-y-2">
                          {graph?.outbound.map((link) => (
                            <LinkCard
                              key={link.link_id}
                              link={link}
                              onClick={() =>
                                navigate(`/t/${link.target_type_slug}?item=${link.target_id}`)
                              }
                            />
                          ))}
                        </div>
                      )}
                    </div>

                    <Separator />

                    <div>
                      <h4 className="font-medium mb-2">Where Used (Inbound)</h4>
                      {graph?.inbound.length === 0 ? (
                        <p className="text-sm text-muted-foreground">Not referenced by any items</p>
                      ) : (
                        <div className="space-y-4">
                          {graph?.inbound.map((group) => (
                            <div key={group.item_type.slug}>
                              <p className="text-sm font-medium text-muted-foreground mb-2">
                                {group.item_type.name}
                              </p>
                              <div className="space-y-1">
                                {group.items.map((inbound) => (
                                  <button
                                    key={inbound.link_id}
                                    className={cn(
                                      'w-full p-2 rounded-md text-left text-sm hover:bg-accent',
                                      inbound.is_suspect && 'ring-1 ring-warning'
                                    )}
                                    onClick={() =>
                                      navigate(
                                        `/t/${group.item_type.slug}?item=${inbound.source_id}`
                                      )
                                    }
                                  >
                                    <div className="flex items-center gap-2">
                                      {inbound.is_suspect && (
                                        <AlertTriangle className="h-3 w-3 text-warning" />
                                      )}
                                      <span className="font-mono">{inbound.source_item_code}</span>
                                      <Badge variant="outline" className="text-xs">
                                        {inbound.source_revision}
                                      </Badge>
                                      <span className="text-muted-foreground truncate">
                                        {inbound.source_label}
                                      </span>
                                    </div>
                                    {inbound.pinned_target_revision && (
                                      <p className="text-xs text-muted-foreground mt-1">
                                        Pinned to Rev {inbound.pinned_target_revision}
                                      </p>
                                    )}
                                  </button>
                                ))}
                              </div>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                </ScrollArea>
              </TabsContent>

              <TabsContent value="audit" className="flex-1 overflow-hidden">
                <ScrollArea className="h-full pr-4">
                  <div className="space-y-2 py-4">
                    {audit.map((entry) => (
                      <div key={entry.id} className="p-2 rounded-md bg-muted/50 text-sm">
                        <div className="flex items-center gap-2 mb-1">
                          <span className="text-xs text-muted-foreground">
                            {formatDate(entry.changed_at)}
                          </span>
                          <Badge variant="outline" className="text-xs">
                            Rev {entry.revision}
                          </Badge>
                          <Badge variant="secondary" className="text-xs">
                            {entry.action}
                          </Badge>
                        </div>
                        {entry.field_key && (
                          <p className="text-xs">
                            Field: <code className="bg-background px-1 rounded">{entry.field_key}</code>
                          </p>
                        )}
                        {(entry.old_value !== null || entry.new_value !== null) && (
                          <p className="text-xs text-muted-foreground">
                            {JSON.stringify(entry.old_value)} → {JSON.stringify(entry.new_value)}
                          </p>
                        )}
                      </div>
                    ))}
                  </div>
                </ScrollArea>
              </TabsContent>
            </Tabs>
          </>
        )}
      </SheetContent>
    </Sheet>
  )
}

function FieldEditor({
  item,
  pendingChanges,
  pendingLinks,
  onFieldChange,
  onLinkChange,
}: {
  item: NonNullable<Awaited<ReturnType<typeof getItem>>>
  pendingChanges: Record<string, unknown>
  pendingLinks: Record<string, string | null>
  onFieldChange: (key: string, value: unknown) => void
  onLinkChange: (key: string, value: string | null) => void
}) {
  const queryClient = useQueryClient()

  // Get field definitions from cached item types
  const itemTypes = queryClient.getQueryData<Awaited<ReturnType<typeof import('@/api/client').listItemTypes>>>([
    'itemTypes',
  ])
  const itemType = itemTypes?.find((t) => t.slug === item.item_type.slug)
  const fields = itemType?.fields || []

  return (
    <div className="space-y-4">
      {fields.map((field) => (
        <FieldInput
          key={field.key}
          field={field}
          value={pendingChanges[field.key] ?? item.properties[field.key]}
          linkValue={item.links[field.key]}
          pendingLink={pendingLinks[field.key]}
          onChange={(v) => onFieldChange(field.key, v)}
          onLinkChange={(v) => onLinkChange(field.key, v)}
        />
      ))}
    </div>
  )
}

function FieldInput({
  field,
  value,
  linkValue,
  pendingLink,
  onChange,
  onLinkChange,
}: {
  field: FieldDefinition
  value: unknown
  linkValue?: HydratedLink
  pendingLink?: string | null
  onChange: (value: unknown) => void
  onLinkChange: (value: string | null) => void
}) {
  const queryClient = useQueryClient()

  // Get target items for record_link
  const itemTypes = queryClient.getQueryData<Awaited<ReturnType<typeof import('@/api/client').listItemTypes>>>([
    'itemTypes',
  ])
  const targetType = itemTypes?.find((t) => t.id === field.config.target_item_type_id)

  const { data: targetItems = [] } = useQuery({
    queryKey: ['items', targetType?.slug],
    queryFn: () => listItems(targetType!.slug),
    enabled: field.data_type === 'record_link' && !!targetType,
  })

  switch (field.data_type) {
    case 'text':
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <Input
            value={(value as string) || ''}
            onChange={(e) => onChange(e.target.value || null)}
          />
        </div>
      )

    case 'number':
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <Input
            type="number"
            value={value != null ? String(value) : ''}
            onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}
          />
        </div>
      )

    case 'boolean':
      return (
        <div className="flex items-center justify-between">
          <Label>{field.name}</Label>
          <Switch
            checked={!!value}
            onCheckedChange={(v) => onChange(v)}
          />
        </div>
      )

    case 'enum':
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <Select
            value={(value as string) || ''}
            onValueChange={(v) => onChange(v || null)}
          >
            <SelectTrigger>
              <SelectValue placeholder="Select..." />
            </SelectTrigger>
            <SelectContent>
              {field.config.options?.map((opt) => (
                <SelectItem key={opt} value={opt}>
                  <Badge style={{ backgroundColor: stringToColor(opt), color: '#fff' }}>{opt}</Badge>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )

    case 'unit_number':
      const unitVal = value as { value?: number; unit?: string } | number | null
      const numValue = typeof unitVal === 'object' ? unitVal?.value : unitVal
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <div className="flex gap-2">
            <Input
              type="number"
              value={numValue != null ? String(numValue) : ''}
              onChange={(e) =>
                onChange(e.target.value ? { value: Number(e.target.value), unit: field.config.unit } : null)
              }
              className="flex-1"
            />
            <span className="flex items-center px-3 bg-muted rounded-md text-sm text-muted-foreground">
              {field.config.unit}
            </span>
          </div>
        </div>
      )

    case 'record_link':
      const currentTarget = pendingLink !== undefined ? pendingLink : linkValue?.target_id
      return (
        <div className="grid gap-2">
          <Label className="flex items-center gap-2">
            <LinkIcon className="h-3 w-3 text-muted-foreground" />
            {field.name}
            <span className="text-xs text-muted-foreground">(Link to {targetType?.name})</span>
            {linkValue?.is_suspect && (
              <Badge variant="warning" className="text-xs">
                <AlertTriangle className="h-3 w-3 mr-1" />
                Suspect
              </Badge>
            )}
          </Label>
          <Select
            value={currentTarget || ''}
            onValueChange={(v) => onLinkChange(v || null)}
          >
            <SelectTrigger>
              <SelectValue placeholder="Select item..." />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="">
                <span className="text-muted-foreground">None</span>
              </SelectItem>
              {targetItems.map((ti) => (
                <SelectItem key={ti.id} value={ti.id}>
                  <span className="font-mono">{ti.item_code}</span>
                  <span className="ml-2 text-muted-foreground">{ti.label}</span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )

    default:
      return null
  }
}

function LinkCard({ link, onClick }: { link: HydratedLink; onClick: () => void }) {
  return (
    <button
      className={cn(
        'w-full p-2 rounded-md text-left text-sm hover:bg-accent',
        link.is_suspect && 'ring-1 ring-warning'
      )}
      onClick={onClick}
    >
      <div className="flex items-center gap-2">
        {link.is_suspect && <AlertTriangle className="h-3 w-3 text-warning" />}
        <span className="font-mono">{link.target_item_code}</span>
        <Badge variant="outline" className="text-xs">
          {link.target_revision}
        </Badge>
        <span className="text-muted-foreground truncate">{link.target_label}</span>
      </div>
      {link.pinned_target_revision && (
        <p className="text-xs text-muted-foreground mt-1">
          Pinned to Rev {link.pinned_target_revision}
        </p>
      )}
    </button>
  )
}
