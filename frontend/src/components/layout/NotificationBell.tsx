import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { AlertTriangle, Bell, CheckCircle2, Clock, FileText, Inbox, XCircle } from 'lucide-react'
import { listNotifications, markAllNotificationsRead, markNotificationRead } from '@/api/client'
import type { AppNotification, NotificationKind } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { ScrollArea } from '@/components/ui/scroll-area'
import { relativeTime } from '@/lib/editConflict'
import { cn, formatDate } from '@/lib/utils'

const KIND_ICON: Record<NotificationKind, { icon: typeof Bell; className: string }> = {
  approval_waiting: { icon: Inbox, className: 'text-warning' },
  approval_progress: { icon: Clock, className: 'text-info' },
  approved: { icon: CheckCircle2, className: 'text-success' },
  rejected: { icon: XCircle, className: 'text-destructive' },
  suspect: { icon: AlertTriangle, className: 'text-warning' },
  report_ready: { icon: FileText, className: 'text-info' },
}

/** Where a notification leads: the approval review, the record itself for suspect links, or a kept report. */
function target(n: AppNotification): string | null {
  if (n.kind === 'report_ready') {
    return n.snapshot_id && n.dashboard_id
      ? `/dashboards/${n.dashboard_id}/reports/${n.snapshot_id}`
      : null
  }
  if (n.draft_id) return `/design-reviews/${n.draft_id}`
  if (!n.item_id) return null
  if (n.kind === 'suspect') {
    return n.type_slug ? `/t/${n.type_slug}?view=table&item=${n.item_id}` : null
  }
  return `/approvals/review/${n.item_id}`
}

/** Header bell: unread count, and the acting user's latest notifications. */
export function NotificationBell() {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)

  const { data } = useQuery({
    queryKey: ['notifications'],
    queryFn: listNotifications,
    refetchInterval: 15_000,
  })
  const unread = data?.unread_count ?? 0
  const items = data?.notifications ?? []

  const refresh = () => queryClient.invalidateQueries({ queryKey: ['notifications'] })
  const readOne = useMutation({ mutationFn: markNotificationRead, onSuccess: refresh })
  const readAll = useMutation({ mutationFn: markAllNotificationsRead, onSuccess: refresh })

  const openNotification = (n: AppNotification) => {
    if (!n.read_at) readOne.mutate(n.id)
    const to = target(n)
    setOpen(false)
    if (to) navigate(to)
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="relative"
          aria-label={unread > 0 ? `Notifications, ${unread} unread` : 'Notifications'}
        >
          <Bell className="h-5 w-5" />
          {unread > 0 && (
            <span className="absolute -top-0.5 -right-0.5 min-w-4 h-4 px-1 rounded-full bg-warning text-warning-foreground text-[10px] font-semibold leading-4 text-center">
              {unread > 99 ? '99+' : unread}
            </span>
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-96 p-0">
        <div className="flex items-center px-3 py-2 border-b">
          <p className="font-medium text-sm">Notifications</p>
          {unread > 0 && (
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto h-7 text-xs"
              onClick={() => readAll.mutate()}
              disabled={readAll.isPending}
            >
              Mark all read
            </Button>
          )}
        </div>
        <ScrollArea className="max-h-[28rem]">
          {items.length === 0 ? (
            <p className="p-6 text-center text-sm text-muted-foreground">
              Nothing yet. Approvals waiting on you, decisions on your submissions and suspect links
              on your records show up here.
            </p>
          ) : (
            <ul>
              {items.map((n) => {
                const { icon: Icon, className } = KIND_ICON[n.kind]
                return (
                  <li key={n.id}>
                    <button
                      className={cn(
                        'w-full text-left flex gap-2.5 px-3 py-2.5 border-b last:border-0 hover:bg-accent/50',
                        !n.read_at && 'bg-accent/30'
                      )}
                      onClick={() => openNotification(n)}
                    >
                      <Icon className={cn('h-4 w-4 mt-0.5 shrink-0', className)} />
                      <span className="flex-1 min-w-0">
                        <span className={cn('block text-sm', !n.read_at && 'font-medium')}>
                          {n.title}
                        </span>
                        {n.body && (
                          <span className="block text-xs text-muted-foreground mt-0.5">
                            {n.body}
                          </span>
                        )}
                        <span
                          className="block text-[11px] text-muted-foreground mt-0.5"
                          title={formatDate(n.created_at)}
                        >
                          {relativeTime(n.created_at)}
                        </span>
                      </span>
                      {!n.read_at && (
                        <span
                          className="h-2 w-2 rounded-full bg-info mt-1.5 shrink-0"
                          aria-label="Unread"
                        />
                      )}
                    </button>
                  </li>
                )
              })}
            </ul>
          )}
        </ScrollArea>
      </PopoverContent>
    </Popover>
  )
}
