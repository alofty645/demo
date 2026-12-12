import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { approveItem, rejectItem, submitItem } from '@/api/client'
import type { HydratedItem } from '@/api/types'

/** Refresh everything a lifecycle change can affect. */
function useInvalidateAfterDecision() {
  const queryClient = useQueryClient()
  return () => {
    for (const key of [
      'item',
      'items',
      'itemGraph',
      'itemAudit',
      'itemRevisions',
      'revisionCompare',
      'itemTypes',
      'approvals',
      'activity',
      'itemApproval',
      'notifications',
      'approvalFlows',
    ]) {
      queryClient.invalidateQueries({ queryKey: [key] })
    }
  }
}

/** Show the server's 403/409 message verbatim; it already says what to do. */
function showRefusal(title: string) {
  return (error: Error) => toast.error(title, { description: error.message })
}

export function useSubmitForApproval(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: ({ id, note }: { id: string; note?: string }) => submitItem(id, note),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(`${item.item_code} Rev ${item.revision} submitted for approval`)
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't submit")(error)
    },
  })
}

export function useApprove(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: ({ id, comment }: { id: string; comment?: string }) => approveItem(id, comment),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(
        item.lifecycle_state === 'Released'
          ? `${item.item_code} Rev ${item.revision} approved and released`
          : `${item.item_code} Rev ${item.revision} approved, on to the next step`
      )
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't approve")(error)
    },
  })
}

export function useReject(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: ({ id, comment }: { id: string; comment: string }) => rejectItem(id, comment),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(`${item.item_code} Rev ${item.revision} sent back to Draft`)
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't reject")(error)
    },
  })
}
