import { useState, useEffect } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { Link as RouterLink, useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import {
  AlertTriangle,
  Link as LinkIcon,
  History,
  CheckCircle,
  Lock,
  GitBranch,
  Send,
  Check,
  X,
  Clock,
  MessageSquareWarning,
} from 'lucide-react'
import {
  getItem,
  getItemGraph,
  getItemAudit,
  updateItem,
  clearSuspect,
  reviseItem,
} from '@/api/client'
import type { FieldDefinition, HydratedLink, LifecycleState, LinkValue, UpdateItem } from '@/api/types'
import { LinkPicker } from '@/components/grid/LinkPicker'
import { linkList, pickedFromLink, type PickedRecord } from '@/lib/links'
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
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { formatDate, cn, stringToColor } from '@/lib/utils'
import { notifySaveRefused, relativeTime } from '@/lib/editConflict'
import { lifecycleLabel } from '@/lib/lifecycle'
import { useCurrentUser } from '@/lib/actor'
import { TextConfirmDialog } from '@/components/dialogs/ApprovalDialogs'
import { useApprove, useReject, useSubmitForApproval } from '@/lib/approvalActions'

interface RecordInspectorSheetProps {
  itemId: string | null
  onClose: () => void
}

export function RecordInspectorSheet({ itemId, onClose }: RecordInspectorSheetProps) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [pendingChanges, setPendingChanges] = useState<Record<string, unknown>>({})
  const [pendingLinks, setPendingLinks] = useState<Record<string, LinkValue>>({})
  // The records behind pendingLinks, so the picker can show codes and names before saving
  const [pendingPicked, setPendingPicked] = useState<Record<string, PickedRecord[]>>({})
  const [confirmAction, setConfirmAction] = useState<'revise' | null>(null)
  const [decisionDialog, setDecisionDialog] = useState<'submit' | 'reject' | null>(null)
  const currentUser = useCurrentUser()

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
    setPendingPicked({})
    setConfirmAction(null)
    setDecisionDialog(null)
  }, [itemId])

  const invalidateItemQueries = () => {
    queryClient.invalidateQueries({ queryKey: ['item'] })
    queryClient.invalidateQueries({ queryKey: ['items'] })
    queryClient.invalidateQueries({ queryKey: ['itemGraph'] })
    queryClient.invalidateQueries({ queryKey: ['itemAudit'] })
    queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
  }

  const updateMutation = useMutation({
    mutationFn: (data: UpdateItem) => updateItem(itemId!, data),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['item', itemId] })
      queryClient.invalidateQueries({ queryKey: ['items'] })
      queryClient.invalidateQueries({ queryKey: ['itemGraph', itemId] })
      queryClient.invalidateQueries({ queryKey: ['itemAudit', itemId] })
      setPendingChanges({})
      setPendingLinks({})
      setPendingPicked({})
      toast.success('Item updated')
    },
    onError: (error: Error) => {
      // Pending edits stay until Reload, which drops them and shows the latest values.
      const reload = () => {
        setPendingChanges({})
        setPendingLinks({})
        setPendingPicked({})
        invalidateItemQueries()
      }
      if (!notifySaveRefused(error, reload)) {
        toast.error(error.message)
      }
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

  const closeDecision = () => {
    setDecisionDialog(null)
    setPendingChanges({})
    setPendingLinks({})
    setPendingPicked({})
  }
  const submitMutation = useSubmitForApproval(closeDecision)
  const approveMutation = useApprove(closeDecision)
  const rejectMutation = useReject(closeDecision)

  const reviseMutation = useMutation({
    mutationFn: () => reviseItem(itemId!),
    onSuccess: (revised) => {
      invalidateItemQueries()
      setConfirmAction(null)
      toast.success(`Created ${revised.item_code} Rev ${revised.revision}`)
      if (item && revised.id && revised.id !== item.id) {
        navigate(`/t/${item.item_type.slug}?item=${revised.id}`)
      }
    },
    onError: (error: Error) => {
      setConfirmAction(null)
      toast.error(error.message)
    },
  })

  const handleSave = () => {
    if (!item) return
    const data: UpdateItem = { expected_updated_at: item.updated_at }
    if (Object.keys(pendingChanges).length > 0) {
      data.properties = pendingChanges
    }
    if (Object.keys(pendingLinks).length > 0) {
      data.links = pendingLinks
    }
    if (data.properties || data.links) {
      updateMutation.mutate(data)
    }
  }

  const handleFieldChange = (key: string, value: unknown) => {
    setPendingChanges((prev) => ({ ...prev, [key]: value }))
  }

  const handleLinkChange = (key: string, picked: PickedRecord[], multiple: boolean) => {
    const value: LinkValue = multiple ? picked.map((p) => p.id) : (picked[0]?.id ?? null)
    setPendingLinks((prev) => ({ ...prev, [key]: value }))
    setPendingPicked((prev) => ({ ...prev, [key]: picked }))
  }

  const hasSuspectLinks = graph?.outbound.some((l) => l.is_suspect) ?? false
  const hasChanges = Object.keys(pendingChanges).length > 0 || Object.keys(pendingLinks).length > 0
  const lifecycle: LifecycleState = item?.lifecycle_state ?? 'Draft'
  const isLatest = item?.is_latest ?? false
  const isEditable = isLatest && lifecycle === 'Draft'
  const canSubmit = isLatest && lifecycle === 'Draft'
  const canRevise = isLatest && lifecycle === 'Released'
  const lifecycleBusy =
    submitMutation.isPending ||
    approveMutation.isPending ||
    rejectMutation.isPending ||
    reviseMutation.isPending

  // Latest approval event on this revision: who submitted (and when), or why it was rejected.
  const approvalEvents = audit.filter(
    (e) => e.item_id === item?.id && ['SUBMIT', 'REJECT', 'APPROVE', 'RELEASE'].includes(e.action)
  )
  const lastApprovalEvent = approvalEvents[approvalEvents.length - 1]
  const submission = lifecycle === 'InReview' && lastApprovalEvent?.action === 'SUBMIT' ? lastApprovalEvent : undefined
  const rejection = lifecycle === 'Draft' && lastApprovalEvent?.action === 'REJECT' ? lastApprovalEvent : undefined
  const isApprover = currentUser?.role === 'Approver'
  const isOwnSubmission = !!submission && !!currentUser && submission.changed_by_id === currentUser.id
  const canDecide = isLatest && lifecycle === 'InReview' && isApprover && !isOwnSubmission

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
                <LifecycleBadge state={lifecycle} />
                {!isLatest && (
                  <Badge variant="outline" className="text-xs">
                    Superseded
                  </Badge>
                )}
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

                    {/* Read-only notice */}
                    {!isEditable && (
                      <div className="p-3 rounded-md bg-muted/50 border text-sm text-muted-foreground flex items-start gap-2">
                        <Lock className="h-4 w-4 mt-0.5 shrink-0" />
                        <span>
                          {!isLatest
                            ? 'This is an older revision and is read-only. Switch to the latest revision to make changes.'
                            : lifecycle === 'Released'
                              ? 'Released items are read-only. Create a new revision to make changes.'
                              : lifecycle === 'InReview'
                                ? 'Waiting for approval, so it is read-only. An approver can reject it back to Draft if it needs changes.'
                                : 'This item is obsolete and read-only.'}
                        </span>
                      </div>
                    )}

                    {/* Approval status */}
                    {submission && (
                      <div className="p-3 rounded-md bg-warning/10 border border-warning/20 text-sm space-y-1">
                        <div className="flex items-center gap-2 font-medium">
                          <Clock className="h-4 w-4 text-warning" />
                          Waiting for approval since {formatDate(submission.changed_at)}
                        </div>
                        <p className="text-muted-foreground">
                          Submitted by {submission.changed_by} {relativeTime(submission.changed_at)}
                        </p>
                        {submission.comment && <p className="italic">“{submission.comment}”</p>}
                      </div>
                    )}
                    {rejection && (
                      <div className="p-3 rounded-md bg-destructive/10 border border-destructive/20 text-sm space-y-1">
                        <div className="flex items-center gap-2 font-medium">
                          <MessageSquareWarning className="h-4 w-4 text-destructive" />
                          Rejected by {rejection.changed_by} {relativeTime(rejection.changed_at)}
                        </div>
                        {rejection.comment && <p>“{rejection.comment}”</p>}
                      </div>
                    )}

                    {/* Item fields */}
                    <FieldEditor
                      readOnly={!isEditable}
                      item={item}
                      pendingChanges={pendingChanges}
                      pendingPicked={pendingPicked}
                      onFieldChange={handleFieldChange}
                      onLinkChange={handleLinkChange}
                    />

                    <Separator />

                    {/* Actions */}
                    <div className="space-y-2">
                      {isEditable && hasChanges && (
                        <Button className="w-full" onClick={handleSave} disabled={updateMutation.isPending}>
                          {updateMutation.isPending ? 'Saving...' : 'Save Changes'}
                        </Button>
                      )}
                      {canSubmit && (
                        <>
                          <Button
                            className="w-full"
                            variant="outline"
                            onClick={() => setDecisionDialog('submit')}
                            disabled={lifecycleBusy || hasChanges || hasSuspectLinks}
                          >
                            <Send className="h-4 w-4 mr-1" />
                            Submit for approval
                          </Button>
                          {hasSuspectLinks && (
                            <p className="text-xs text-muted-foreground">
                              Clear the suspect links above before submitting.
                            </p>
                          )}
                          {!hasSuspectLinks && hasChanges && (
                            <p className="text-xs text-muted-foreground">
                              Save or discard your changes before submitting.
                            </p>
                          )}
                        </>
                      )}
                      {canDecide && (
                        <div className="flex gap-2">
                          <Button
                            className="flex-1"
                            onClick={() => approveMutation.mutate(item.id)}
                            disabled={lifecycleBusy}
                          >
                            <Check className="h-4 w-4 mr-1" />
                            Approve
                          </Button>
                          <Button
                            className="flex-1"
                            variant="outline"
                            onClick={() => setDecisionDialog('reject')}
                            disabled={lifecycleBusy}
                          >
                            <X className="h-4 w-4 mr-1" />
                            Reject
                          </Button>
                        </div>
                      )}
                      {isLatest && lifecycle === 'InReview' && !canDecide && currentUser && (
                        <p className="text-xs text-muted-foreground">
                          {isOwnSubmission
                            ? 'You submitted this, so another approver must decide.'
                            : 'Only approvers can approve or reject. Switch "Acting as" to an approver to decide.'}
                        </p>
                      )}
                      {canRevise && (
                        <Button
                          className="w-full"
                          variant="outline"
                          onClick={() => setConfirmAction('revise')}
                          disabled={lifecycleBusy}
                        >
                          <GitBranch className="h-4 w-4 mr-1" />
                          Create new revision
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
                    <RouterLink
                      to={`/activity?item_code=${encodeURIComponent(item.item_code)}`}
                      className="text-sm text-primary hover:underline"
                    >
                      See all activity for {item.item_code} →
                    </RouterLink>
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
                        {entry.comment && <p className="text-xs italic mt-1">“{entry.comment}”</p>}
                        <p className="text-xs text-muted-foreground mt-1">by {entry.changed_by}</p>
                      </div>
                    ))}
                  </div>
                </ScrollArea>
              </TabsContent>
            </Tabs>
          </>
        )}
      </SheetContent>

      <Dialog
        open={confirmAction !== null}
        onOpenChange={(open) => !open && !lifecycleBusy && setConfirmAction(null)}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {`Create a new revision of ${item?.item_code}?`}
            </DialogTitle>
            <DialogDescription>
              {`Rev ${item?.revision} stays released. A new Draft revision will be created for you to edit, and unpinned links that point to this item will be flagged as suspect.`}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              variant="outline"
              onClick={() => setConfirmAction(null)}
              disabled={lifecycleBusy}
            >
              Cancel
            </Button>
            <Button
              onClick={() => reviseMutation.mutate()}
              disabled={lifecycleBusy}
            >
              {lifecycleBusy ? 'Working...' : 'Create Revision'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <TextConfirmDialog
        open={decisionDialog === 'submit'}
        onOpenChange={(open) => !open && setDecisionDialog(null)}
        title={`Submit ${item?.item_code} Rev ${item?.revision} for approval?`}
        description="The record locks while it waits. An approver releases it, or rejects it back to Draft with a reason."
        label="Note for the approver"
        placeholder="What changed and why"
        required={false}
        confirmLabel="Submit"
        busy={submitMutation.isPending}
        onConfirm={(note) => item && submitMutation.mutate({ id: item.id, note })}
      />
      <TextConfirmDialog
        open={decisionDialog === 'reject'}
        onOpenChange={(open) => !open && setDecisionDialog(null)}
        title={`Reject ${item?.item_code} Rev ${item?.revision}?`}
        description="It goes back to Draft so the engineer can fix it. Your reason is kept in the activity log."
        label="Reason"
        placeholder="What needs to change"
        required
        confirmLabel="Reject"
        busy={rejectMutation.isPending}
        onConfirm={(comment) => item && rejectMutation.mutate({ id: item.id, comment })}
      />
    </Sheet>
  )
}

function LifecycleBadge({ state }: { state: LifecycleState }) {
  const variant =
    state === 'Released'
      ? 'success'
      : state === 'Obsolete'
        ? 'secondary'
        : state === 'InReview'
          ? 'warning'
          : 'info'
  return (
    <Badge variant={variant} className="text-xs">
      {lifecycleLabel(state)}
    </Badge>
  )
}

function FieldEditor({
  readOnly,
  item,
  pendingChanges,
  pendingPicked,
  onFieldChange,
  onLinkChange,
}: {
  readOnly: boolean
  item: NonNullable<Awaited<ReturnType<typeof getItem>>>
  pendingChanges: Record<string, unknown>
  pendingPicked: Record<string, PickedRecord[]>
  onFieldChange: (key: string, value: unknown) => void
  onLinkChange: (key: string, picked: PickedRecord[], multiple: boolean) => void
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
          disabled={readOnly}
          value={pendingChanges[field.key] ?? item.properties[field.key]}
          links={linkList(item.links[field.key])}
          pendingPicked={pendingPicked[field.key]}
          onChange={(v) => onFieldChange(field.key, v)}
          onLinkChange={(picked) => onLinkChange(field.key, picked, !!field.config.allow_multiple)}
        />
      ))}
    </div>
  )
}

function FieldInput({
  field,
  disabled,
  value,
  links,
  pendingPicked,
  onChange,
  onLinkChange,
}: {
  field: FieldDefinition
  disabled: boolean
  value: unknown
  links: HydratedLink[]
  pendingPicked?: PickedRecord[]
  onChange: (value: unknown) => void
  onLinkChange: (picked: PickedRecord[]) => void
}) {
  const [pickerOpen, setPickerOpen] = useState(false)
  const queryClient = useQueryClient()

  // Get target items for record_link
  const itemTypes = queryClient.getQueryData<Awaited<ReturnType<typeof import('@/api/client').listItemTypes>>>([
    'itemTypes',
  ])
  const targetType = itemTypes?.find((t) => t.id === field.config.target_item_type_id)

  switch (field.data_type) {
    case 'text':
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <Input
            disabled={disabled}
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
            disabled={disabled}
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
            disabled={disabled}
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
            disabled={disabled}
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

    case 'unit_number': {
      const unitVal = value as { value?: number; unit?: string } | number | null
      const numValue = typeof unitVal === 'object' ? unitVal?.value : unitVal
      return (
        <div className="grid gap-2">
          <Label>{field.name}</Label>
          <div className="flex gap-2">
            <Input
              type="number"
              disabled={disabled}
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
    }

    case 'record_link': {
      const multiple = !!field.config.allow_multiple
      const picked = pendingPicked ?? links.map(pickedFromLink)
      const suspect = links.some((l) => l.is_suspect)
      return (
        <div className="grid gap-2">
          <Label className="flex items-center gap-2">
            <LinkIcon className="h-3 w-3 text-muted-foreground" />
            {field.name}
            <span className="text-xs text-muted-foreground">
              (Link to {multiple ? 'several ' : ''}
              {targetType?.name})
            </span>
            {suspect && (
              <Badge variant="warning" className="text-xs">
                <AlertTriangle className="h-3 w-3 mr-1" />
                Suspect
              </Badge>
            )}
          </Label>
          {!pickerOpen && (
            <div className="flex items-center gap-2">
              <div className="flex flex-1 flex-wrap gap-1 min-h-9 items-center rounded-md border px-2 py-1">
                {picked.length === 0 && <span className="text-sm text-muted-foreground">None</span>}
                {picked.map((p) => (
                  <span key={p.id} className="inline-flex items-center gap-1 rounded bg-secondary px-2 py-0.5 text-xs">
                    <span className="font-mono">{p.item_code}</span>
                    <span className="text-muted-foreground truncate max-w-[160px]">{p.label}</span>
                  </span>
                ))}
              </div>
              {!disabled && targetType && (
                <Button variant="outline" size="sm" onClick={() => setPickerOpen(true)}>
                  {picked.length === 0 ? 'Choose' : multiple ? 'Edit' : 'Change'}
                </Button>
              )}
            </div>
          )}
          {pickerOpen && targetType && (
            <div className="grid gap-2">
              <LinkPicker
                targetSlug={targetType.slug}
                targetName={targetType.name}
                multiple={multiple}
                selected={picked}
                autoFocus
                onChange={(next) => {
                  onLinkChange(next)
                  if (!multiple) setPickerOpen(false)
                }}
              />
              {multiple && (
                <Button variant="outline" size="sm" className="justify-self-end" onClick={() => setPickerOpen(false)}>
                  Done
                </Button>
              )}
            </div>
          )}
        </div>
      )
    }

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
