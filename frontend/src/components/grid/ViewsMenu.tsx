import { useState } from 'react'
import { Bookmark, Check, Pencil, Save, Trash2 } from 'lucide-react'
import type { SavedViews } from './useSavedViews'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { validationMessage } from '@/lib/links'
import { cn } from '@/lib/utils'

/** The "Views" button: switch, save, update, rename and delete your layouts. */
export function ViewsMenu({ views: sv }: { views: SavedViews }) {
  const [open, setOpen] = useState(false)
  const [naming, setNaming] = useState<'new' | 'rename' | null>(null)
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const { views, active, dirty } = sv

  const close = () => {
    setOpen(false)
    setNaming(null)
    setError(null)
  }

  const submitName = async () => {
    setError(null)
    try {
      if (naming === 'rename' && active) await sv.rename.mutateAsync({ view: active, name })
      else await sv.saveAs.mutateAsync(name)
      close()
    } catch (e) {
      setError(validationMessage(e) ?? (e as Error).message)
    }
  }

  return (
    <Popover open={open} onOpenChange={(o) => (o ? setOpen(true) : close())}>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" data-testid="views-button">
          <Bookmark className="h-4 w-4 mr-1" />
          <span className="max-w-40 truncate">{active?.name ?? 'Default view'}</span>
          {dirty && active && (
            <span className="ml-1.5 h-1.5 w-1.5 rounded-full bg-warning" title="Layout changed" />
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-72 p-2">
        <p className="px-2 pb-1 text-xs text-muted-foreground">
          Your views of this table: column order, widths, hidden and pinned columns, sorts and
          filters. Only you see them.
        </p>
        <div className="max-h-64 overflow-y-auto py-1">
          <ViewRow
            label="Default view"
            selected={!active}
            onClick={() => {
              sv.apply(null)
              close()
            }}
          />
          {views.map((v) => (
            <ViewRow
              key={v.id}
              label={v.name}
              selected={active?.id === v.id}
              onClick={() => {
                sv.apply(v)
                close()
              }}
            />
          ))}
        </div>
        <div className="border-t pt-2 mt-1 space-y-1">
          {naming ? (
            <form
              className="space-y-2 px-1"
              onSubmit={(e) => {
                e.preventDefault()
                submitName()
              }}
            >
              <Input
                autoFocus
                value={name}
                placeholder="View name, e.g. Heavy parts"
                onChange={(e) => setName(e.target.value)}
                className="h-8"
              />
              {error && <p className="text-xs text-destructive-foreground">{error}</p>}
              <div className="flex gap-2 justify-end">
                <Button type="button" variant="ghost" size="sm" onClick={() => setNaming(null)}>
                  Cancel
                </Button>
                <Button type="submit" size="sm" disabled={!name.trim()}>
                  {naming === 'rename' ? 'Rename' : 'Save'}
                </Button>
              </div>
            </form>
          ) : (
            <>
              {active && dirty && (
                <MenuButton
                  icon={<Save className="h-3.5 w-3.5" />}
                  onClick={() => {
                    sv.overwrite.mutate(active)
                    close()
                  }}
                >
                  Save changes to "{active.name}"
                </MenuButton>
              )}
              <MenuButton
                icon={<Bookmark className="h-3.5 w-3.5" />}
                onClick={() => {
                  setName('')
                  setNaming('new')
                }}
              >
                Save current layout as a new view…
              </MenuButton>
              {active && (
                <>
                  <MenuButton
                    icon={<Pencil className="h-3.5 w-3.5" />}
                    onClick={() => {
                      setName(active.name)
                      setNaming('rename')
                    }}
                  >
                    Rename "{active.name}"
                  </MenuButton>
                  <MenuButton
                    icon={<Trash2 className="h-3.5 w-3.5" />}
                    onClick={() => {
                      sv.remove.mutate(active)
                      close()
                    }}
                  >
                    Delete "{active.name}"
                  </MenuButton>
                </>
              )}
            </>
          )}
        </div>
      </PopoverContent>
    </Popover>
  )
}

function ViewRow({
  label,
  selected,
  onClick,
}: {
  label: string
  selected: boolean
  onClick: () => void
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        'w-full flex items-center gap-2 px-2 py-1.5 rounded text-sm text-left hover:bg-accent',
        selected && 'font-medium'
      )}
    >
      <Check className={cn('h-3.5 w-3.5 shrink-0', !selected && 'invisible')} />
      <span className="truncate">{label}</span>
    </button>
  )
}

function MenuButton({
  icon,
  onClick,
  children,
}: {
  icon: React.ReactNode
  onClick: () => void
  children: React.ReactNode
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="w-full flex items-center gap-2 px-2 py-1.5 rounded text-sm text-left hover:bg-accent"
    >
      {icon}
      <span className="truncate">{children}</span>
    </button>
  )
}
