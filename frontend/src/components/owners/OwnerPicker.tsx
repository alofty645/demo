import { ReactNode, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Check, User as UserIcon, Users } from 'lucide-react'
import { listGroups, listUsers } from '@/api/client'
import type { OwnerRef } from '@/api/types'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { cn } from '@/lib/utils'

/**
 * Pick a person or a group as owner. `clearLabel` adds a first option that
 * picks no owner (e.g. "Table owner" to go back to the table's default).
 */
export function OwnerPicker({
  value,
  onPick,
  clearLabel,
  children,
  align = 'start',
}: {
  value: OwnerRef | null
  onPick: (owner: OwnerRef | null) => void
  clearLabel?: string
  children: ReactNode
  align?: 'start' | 'end'
}) {
  const [open, setOpen] = useState(false)
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers })
  const { data: groups = [] } = useQuery({ queryKey: ['groups'], queryFn: listGroups })

  const pick = (owner: OwnerRef | null) => {
    setOpen(false)
    onPick(owner)
  }
  const isOn = (kind: string, id: string) => value?.kind === kind && value.id === id

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align={align} className="w-72 p-1 max-h-96 overflow-y-auto">
        {clearLabel && (
          <Option on={value === null} onClick={() => pick(null)}>
            <span className="text-muted-foreground">{clearLabel}</span>
          </Option>
        )}
        {groups.length > 0 && <Heading>Groups</Heading>}
        {groups.map((g) => (
          <Option
            key={g.id}
            on={isOn('group', g.id)}
            onClick={() => pick({ kind: 'group', id: g.id })}
          >
            <Users className="h-3.5 w-3.5 text-muted-foreground" />
            <span>{g.name}</span>
            <span className="text-xs text-muted-foreground truncate">
              {g.members.map((m) => m.name).join(', ')}
            </span>
          </Option>
        ))}
        <Heading>People</Heading>
        {users.map((u) => (
          <Option
            key={u.id}
            on={isOn('user', u.id)}
            onClick={() => pick({ kind: 'user', id: u.id })}
          >
            <UserIcon className="h-3.5 w-3.5 text-muted-foreground" />
            <span>{u.name}</span>
            <span className="text-xs text-muted-foreground truncate">{u.title}</span>
          </Option>
        ))}
      </PopoverContent>
    </Popover>
  )
}

function Heading({ children }: { children: ReactNode }) {
  return <p className="px-2 pt-2 pb-1 text-xs font-medium text-muted-foreground">{children}</p>
}

function Option({
  on,
  onClick,
  children,
}: {
  on: boolean
  onClick: () => void
  children: ReactNode
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        'w-full flex items-center gap-2 rounded px-2 py-1.5 text-sm text-left hover:bg-accent',
        on && 'bg-accent/60'
      )}
    >
      <Check className={cn('h-3.5 w-3.5 shrink-0', on ? 'opacity-100' : 'opacity-0')} />
      {children}
    </button>
  )
}
