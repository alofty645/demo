import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { UserRound } from 'lucide-react'
import { listUsers } from '@/api/client'
import { getActorId, setActorId } from '@/lib/actor'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'

/** Header dropdown for the demo identity that every write is stamped with. */
export function ActingAsPicker() {
  const queryClient = useQueryClient()
  const [actorId, setActor] = useState(getActorId)
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers })

  const current = users.find((u) => u.id === actorId)

  const handleChange = (id: string) => {
    setActorId(id)
    setActor(id)
    queryClient.invalidateQueries()
  }

  return (
    <div className="ml-auto flex flex-col items-end">
      <Select value={actorId} onValueChange={handleChange}>
        <SelectTrigger className="h-8 min-w-64 gap-2" aria-label="Acting as">
          <UserRound className="h-4 w-4 text-muted-foreground" />
          <SelectValue placeholder="Acting as…">
            {current ? `Acting as: ${current.name}, ${current.title}` : 'Acting as…'}
          </SelectValue>
        </SelectTrigger>
        <SelectContent align="end">
          {users.map((u) => (
            <SelectItem key={u.id} value={u.id}>
              <span className="flex flex-col">
                <span>{u.name}</span>
                <span className="text-xs text-muted-foreground">
                  {u.title} · {u.role}
                </span>
              </span>
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <p className="text-[11px] text-muted-foreground mt-0.5">Demo identity, sign-in comes later.</p>
    </div>
  )
}
