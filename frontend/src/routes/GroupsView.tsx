import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2, Users } from 'lucide-react'
import { toast } from 'sonner'
import {
  ApiRequestError,
  createGroup,
  deleteGroup,
  listGroups,
  listUsers,
  updateGroup,
} from '@/api/client'
import type { Group, GroupInput, User } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { ScrollArea } from '@/components/ui/scroll-area'
import { cn } from '@/lib/utils'

/**
 * Groups of people. A group can own tables and records (its members see them
 * in My work) and can approve a step of an approval flow.
 */
export function GroupsView() {
  const queryClient = useQueryClient()
  const { data: groups = [], isLoading } = useQuery({ queryKey: ['groups'], queryFn: listGroups })
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers })
  const [editing, setEditing] = useState<string | 'new' | null>(null)

  const remove = useMutation({
    mutationFn: (g: Group) => deleteGroup(g.id),
    onSuccess: (_, g) => {
      queryClient.invalidateQueries({ queryKey: ['groups'] })
      toast.success(`Deleted ${g.name}`)
    },
    onError: (error: Error) =>
      toast.error("Couldn't delete the group", { description: error.message }),
  })

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex items-center gap-3">
        <Users className="h-5 w-5" />
        <h2 className="text-xl font-semibold">Groups</h2>
        <span className="text-sm text-muted-foreground">
          Groups can own tables and records, and approve steps of an approval flow
        </span>
        <Button
          size="sm"
          className="ml-auto"
          disabled={editing !== null}
          onClick={() => setEditing('new')}
        >
          <Plus className="h-4 w-4" />
          New group
        </Button>
      </div>
      <ScrollArea className="flex-1">
        <div className="p-4 space-y-3 max-w-4xl">
          {isLoading && <p className="text-sm text-muted-foreground">Loading…</p>}
          {editing === 'new' && <GroupEditor users={users} onDone={() => setEditing(null)} />}
          {!isLoading && groups.length === 0 && editing !== 'new' && (
            <p className="text-sm text-muted-foreground">
              No groups yet. Make one for each team, e.g. "Mechanical design".
            </p>
          )}
          {groups.map((g) =>
            editing === g.id ? (
              <GroupEditor key={g.id} group={g} users={users} onDone={() => setEditing(null)} />
            ) : (
              <div key={g.id} className="rounded-lg border bg-card p-4 flex items-start gap-3">
                <div className="flex-1 space-y-1">
                  <div className="flex items-center gap-2">
                    <h3 className="font-medium">{g.name}</h3>
                    <span className="text-xs text-muted-foreground">
                      {g.members.length} {g.members.length === 1 ? 'person' : 'people'}
                    </span>
                  </div>
                  {g.description && (
                    <p className="text-sm text-muted-foreground">{g.description}</p>
                  )}
                  <p className="text-sm">
                    {g.members.map((m) => m.name).join(', ') || (
                      <span className="text-muted-foreground">Nobody yet</span>
                    )}
                  </p>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={editing !== null}
                  onClick={() => setEditing(g.id)}
                >
                  <Pencil className="h-3.5 w-3.5" />
                  Edit
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-8 w-8"
                  aria-label={`Delete ${g.name}`}
                  disabled={editing !== null || remove.isPending}
                  onClick={() => remove.mutate(g)}
                >
                  <Trash2 className="h-4 w-4" />
                </Button>
              </div>
            )
          )}
        </div>
      </ScrollArea>
    </div>
  )
}

function GroupEditor({
  group,
  users,
  onDone,
}: {
  group?: Group
  users: User[]
  onDone: () => void
}) {
  const queryClient = useQueryClient()
  const [name, setName] = useState(group?.name ?? '')
  const [description, setDescription] = useState(group?.description ?? '')
  const [members, setMembers] = useState<string[]>(group?.members.map((m) => m.id) ?? [])
  const [error, setError] = useState<string | null>(null)

  const save = useMutation({
    mutationFn: (input: GroupInput) => (group ? updateGroup(group.id, input) : createGroup(input)),
    onSuccess: (saved) => {
      queryClient.invalidateQueries({ queryKey: ['groups'] })
      queryClient.invalidateQueries({ queryKey: ['my-work'] })
      toast.success(`${saved.name} saved`)
      onDone()
    },
    onError: (e: Error) => {
      const details = e instanceof ApiRequestError ? e.details : undefined
      setError((details && (Object.values(details)[0] as string)) || e.message)
    },
  })

  const toggle = (id: string) =>
    setMembers((prev) => (prev.includes(id) ? prev.filter((m) => m !== id) : [...prev, id]))

  return (
    <div className="rounded-lg border-2 border-info/50 bg-card p-4 space-y-3">
      <div className="flex gap-2">
        <Input
          aria-label="Group name"
          placeholder="Group name, e.g. Mechanical design"
          value={name}
          onChange={(e) => {
            setName(e.target.value)
            setError(null)
          }}
          className="max-w-xs"
          autoFocus
        />
        <Input
          aria-label="Description"
          placeholder="What the group does (optional)"
          value={description}
          onChange={(e) => setDescription(e.target.value)}
        />
      </div>
      <div className="space-y-1.5">
        <p className="text-xs text-muted-foreground">Members</p>
        <div className="flex flex-wrap gap-1.5">
          {users.map((u) => {
            const on = members.includes(u.id)
            return (
              <button
                key={u.id}
                type="button"
                aria-pressed={on}
                onClick={() => toggle(u.id)}
                className={cn(
                  'rounded-full border px-3 py-1 text-xs transition-colors',
                  on
                    ? 'bg-info/20 border-info text-foreground'
                    : 'text-muted-foreground hover:bg-accent/50'
                )}
              >
                {u.name}
                <span className="text-muted-foreground"> · {u.title}</span>
              </button>
            )
          })}
        </div>
      </div>
      {error && <p className="text-xs text-destructive">{error}</p>}
      <div className="flex justify-end gap-2">
        <Button variant="outline" size="sm" onClick={onDone} disabled={save.isPending}>
          Cancel
        </Button>
        <Button
          size="sm"
          disabled={save.isPending}
          onClick={() =>
            save.mutate({ name, description: description.trim() || null, member_ids: members })
          }
        >
          {save.isPending ? 'Saving…' : group ? 'Save group' : 'Create group'}
        </Button>
      </div>
    </div>
  )
}
