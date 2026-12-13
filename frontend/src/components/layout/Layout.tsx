import { ReactNode, useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useLocation, useNavigate, useParams } from 'react-router-dom'
import {
  Camera,
  ClipboardCheck,
  FileSpreadsheet,
  Gauge,
  History,
  Inbox,
  LayoutDashboard,
  Network,
  Radar,
  Search,
  Users,
} from 'lucide-react'
import { listApprovals, listItemTypes, search } from '@/api/client'
import type { ItemTypeWithFields, SearchResult } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from '@/components/ui/command'
import { NewTableDialog } from '@/components/dialogs/NewTableDialog'
import { ImportDialog } from '@/components/dialogs/ImportDialog'
import { ActingAsPicker } from '@/components/layout/ActingAsPicker'
import { SignedInUser } from '@/components/layout/SignedInUser'
import { authMode } from '@/lib/auth'
import { NotificationBell } from '@/components/layout/NotificationBell'
import { cn } from '@/lib/utils'
import { tableIcon } from '@/lib/tableIcons'
import { useWindchillStatus, windchillKind } from '@/lib/windchill'
import { WindchillMark } from '@/components/windchill/WindchillMark'
import { WindchillSyncPanel } from '@/components/windchill/WindchillSyncPanel'

interface LayoutProps {
  children: ReactNode
}

export function Layout({ children }: LayoutProps) {
  const { slug } = useParams<{ slug: string }>()
  const navigate = useNavigate()
  const [searchOpen, setSearchOpen] = useState(false)
  const [searchQuery, setSearchQuery] = useState('')
  const [searchResults, setSearchResults] = useState<SearchResult[]>([])
  const [newTableOpen, setNewTableOpen] = useState(false)
  const [importOpen, setImportOpen] = useState(false)

  const { data: itemTypes = [] } = useQuery({
    queryKey: ['itemTypes'],
    queryFn: listItemTypes,
  })
  // Windchill tables are read-only copies; they get their own section
  const ownTables = itemTypes.filter((t) => !windchillKind(t))
  // Shown once something refers to them (or while open)
  const windchillTables = itemTypes.filter(
    (t) => windchillKind(t) && (t.item_count > 0 || t.slug === slug)
  )
  const { data: windchillStatus } = useWindchillStatus()
  const { pathname } = useLocation()
  const { data: pending = [] } = useQuery({
    queryKey: ['approvals'],
    queryFn: listApprovals,
    refetchInterval: 30_000,
  })
  // What the acting user can decide now
  const waitingOnMe = pending.filter((p) => p.can_decide).length

  // Global keyboard shortcut for search
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (e.key === 'k' && (e.metaKey || e.ctrlKey)) {
        e.preventDefault()
        setSearchOpen((open) => !open)
      }
    }
    document.addEventListener('keydown', down)
    return () => document.removeEventListener('keydown', down)
  }, [])

  // Debounced search
  useEffect(() => {
    if (searchQuery.length < 2) {
      setSearchResults([])
      return
    }
    const timer = setTimeout(async () => {
      try {
        const results = await search(searchQuery)
        setSearchResults(results)
      } catch {
        setSearchResults([])
      }
    }, 200)
    return () => clearTimeout(timer)
  }, [searchQuery])

  const handleSelectResult = (result: SearchResult) => {
    setSearchOpen(false)
    setSearchQuery('')
    navigate(`/t/${result.item_type.slug}?item=${result.id}`)
  }

  // Group search results by item type
  const groupedResults = searchResults.reduce<Record<string, SearchResult[]>>((acc, result) => {
    const key = result.item_type.name
    if (!acc[key]) acc[key] = []
    acc[key].push(result)
    return acc
  }, {})

  return (
    <div className="flex h-screen bg-background print:block print:h-auto">
      {/* Sidebar */}
      <aside className="w-64 border-r bg-card flex flex-col print:hidden">
        <div className="p-4 border-b">
          <h1 className="text-lg font-semibold">PLM Platform</h1>
          <p className="text-xs text-muted-foreground">Phase 1 MVP</p>
        </div>

        <div className="p-2 border-b space-y-0.5">
          <NavLink
            icon={<ClipboardCheck className="h-4 w-4" />}
            label="My work"
            isActive={pathname === '/my-work'}
            onClick={() => navigate('/my-work')}
          />
          <NavLink
            icon={<Inbox className="h-4 w-4" />}
            label="Approvals"
            isActive={pathname.startsWith('/approvals')}
            onClick={() => navigate('/approvals')}
            badge={waitingOnMe > 0 ? waitingOnMe : undefined}
          />
          <NavLink
            icon={<History className="h-4 w-4" />}
            label="Activity"
            isActive={pathname === '/activity'}
            onClick={() => navigate('/activity')}
          />
          <NavLink
            icon={<Gauge className="h-4 w-4" />}
            label="Data quality"
            isActive={pathname === '/quality'}
            onClick={() => navigate('/quality')}
          />
          <NavLink
            icon={<LayoutDashboard className="h-4 w-4" />}
            label="Dashboards"
            isActive={pathname.startsWith('/dashboards')}
            onClick={() => navigate('/dashboards')}
          />
          <NavLink
            icon={<Camera className="h-4 w-4" />}
            label="Baselines"
            isActive={pathname.startsWith('/baselines')}
            onClick={() => navigate('/baselines')}
          />
          <NavLink
            icon={<Network className="h-4 w-4" />}
            label="Relationship map"
            isActive={pathname === '/graph'}
            onClick={() => navigate('/graph')}
          />
          <NavLink
            icon={<Radar className="h-4 w-4" />}
            label="Impact"
            isActive={pathname === '/impact'}
            onClick={() => navigate('/impact')}
          />
          <NavLink
            icon={<Users className="h-4 w-4" />}
            label="Groups"
            isActive={pathname === '/groups'}
            onClick={() => navigate('/groups')}
          />
        </div>

        <ScrollArea className="flex-1">
          <div className="p-2">
            <p className="px-2 py-1 text-xs font-medium text-muted-foreground uppercase">Tables</p>
            {ownTables.map((itemType) => (
              <TableListItem
                key={itemType.id}
                itemType={itemType}
                isActive={slug === itemType.slug}
                onClick={() => navigate(`/t/${itemType.slug}`)}
              />
            ))}
            {(windchillTables.length > 0 || windchillStatus?.enabled) && (
              <>
                <p className="px-2 pt-3 pb-1 text-xs font-medium text-muted-foreground uppercase flex items-center gap-1.5">
                  Windchill <WindchillMark />
                </p>
                {windchillTables.map((itemType) => (
                  <TableListItem
                    key={itemType.id}
                    itemType={itemType}
                    isActive={slug === itemType.slug}
                    onClick={() => navigate(`/t/${itemType.slug}`)}
                  />
                ))}
                <WindchillSyncPanel />
              </>
            )}
          </div>
        </ScrollArea>

        <div className="p-2 border-t space-y-2">
          <Button variant="outline" className="w-full" onClick={() => setNewTableOpen(true)}>
            + New Table
          </Button>
          <Button variant="ghost" className="w-full" onClick={() => setImportOpen(true)}>
            <FileSpreadsheet className="h-4 w-4 mr-1" />
            New table from spreadsheet
          </Button>
        </div>
      </aside>

      {/* Main content */}
      <div className="flex-1 flex flex-col overflow-hidden print:block print:overflow-visible">
        {/* Top bar */}
        <header className="h-16 border-b flex items-center px-4 gap-4 print:hidden">
          <Button
            variant="outline"
            className="w-64 justify-start text-muted-foreground"
            onClick={() => setSearchOpen(true)}
          >
            <Search className="mr-2 h-4 w-4" />
            Search...
            <kbd className="ml-auto pointer-events-none inline-flex h-5 select-none items-center gap-1 rounded border bg-muted px-1.5 font-mono text-[10px] font-medium text-muted-foreground">
              <span className="text-xs">⌘</span>K
            </kbd>
          </Button>
          <div className="ml-auto flex items-center gap-3">
            <NotificationBell />
            {authMode() === 'entra' ? <SignedInUser /> : <ActingAsPicker />}
          </div>
        </header>

        {/* Page content */}
        <main className="flex-1 overflow-hidden print:overflow-visible">{children}</main>
      </div>

      {/* Search command dialog */}
      <CommandDialog open={searchOpen} onOpenChange={setSearchOpen}>
        <CommandInput
          placeholder="Search items..."
          value={searchQuery}
          onValueChange={setSearchQuery}
        />
        <CommandList>
          <CommandEmpty>No results found.</CommandEmpty>
          {Object.entries(groupedResults).map(([typeName, results]) => (
            <CommandGroup key={typeName} heading={typeName}>
              {results.map((result) => (
                <CommandItem key={result.id} onSelect={() => handleSelectResult(result)}>
                  <div className="flex items-center gap-2 flex-1">
                    <span className="font-mono text-sm">{result.item_code}</span>
                    <span className="text-muted-foreground">•</span>
                    <span>{result.label}</span>
                  </div>
                  <Badge variant="outline" className="text-xs">
                    Rev {result.revision}
                  </Badge>
                </CommandItem>
              ))}
            </CommandGroup>
          ))}
        </CommandList>
      </CommandDialog>

      {/* New table dialog */}
      <NewTableDialog open={newTableOpen} onOpenChange={setNewTableOpen} />
      <ImportDialog open={importOpen} onOpenChange={setImportOpen} itemType={null} />
    </div>
  )
}

function NavLink({
  icon,
  label,
  isActive,
  onClick,
  badge,
}: {
  icon: ReactNode
  label: string
  isActive: boolean
  onClick: () => void
  badge?: number
}) {
  return (
    <button
      className={cn(
        'w-full flex items-center gap-2 px-2 py-1.5 rounded-md text-sm transition-colors',
        isActive ? 'bg-accent text-accent-foreground' : 'hover:bg-accent/50'
      )}
      onClick={onClick}
    >
      {icon}
      <span className="flex-1 text-left">{label}</span>
      {badge !== undefined && (
        <Badge variant="warning" className="text-xs" aria-label={`${badge} waiting`}>
          {badge}
        </Badge>
      )}
    </button>
  )
}

function TableListItem({
  itemType,
  isActive,
  onClick,
}: {
  itemType: ItemTypeWithFields
  isActive: boolean
  onClick: () => void
}) {
  const IconComponent = tableIcon(itemType.icon)

  return (
    <button
      className={cn(
        'w-full flex items-center gap-2 px-2 py-1.5 rounded-md text-sm transition-colors',
        isActive ? 'bg-accent text-accent-foreground' : 'hover:bg-accent/50'
      )}
      onClick={onClick}
    >
      <IconComponent className="h-4 w-4" />
      <span className="flex-1 text-left truncate">{itemType.name}</span>
      <Badge variant="secondary" className="text-xs">
        {itemType.item_count}
      </Badge>
    </button>
  )
}
