import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  ExternalLink,
  Crosshair,
  Maximize2,
  Minus,
  Network,
  Plus,
} from 'lucide-react'
import { getRelationshipGraph, listItemTypes } from '@/api/client'
import type { GraphEdge, GraphNode } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { SERIES_COLORS, SURFACE } from '@/lib/dashboard'
import { bounds, layoutGraph, type Point } from '@/lib/graphLayout'
import { tableIcon } from '@/lib/tableIcons'
import { cn } from '@/lib/utils'

/** Amber, the colour the rest of the app uses for suspect links. */
const SUSPECT = 'oklch(0.769 0.188 70.08)'
const EDGE = 'oklch(0.55 0 0)'
/**
 * Table colours skip the amber slot, which is kept for suspect links, and put
 * purple before green so green never sits next to teal.
 */
const TABLE_COLORS = [0, 1, 2, 4, 6, 5, 7].map((i) => SERIES_COLORS[i])
const DEPTHS = [1, 2, 3]

interface View {
  k: number
  x: number
  y: number
}

/**
 * Relationship map: every record as a dot coloured by its table, every link
 * as a line, suspect links in amber. With `?focus=<id>` it shows only the
 * records within a few links of one record.
 */
export function GraphView() {
  const navigate = useNavigate()
  const [searchParams, setSearchParams] = useSearchParams()
  const focusParam = searchParams.get('focus')
  const depth = Number(searchParams.get('depth')) || 2

  const {
    data: graph,
    isLoading,
    error,
  } = useQuery({
    queryKey: ['relationshipGraph', focusParam, depth],
    queryFn: () => getRelationshipGraph(focusParam, depth),
  })
  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })

  // Colour by the table's place in the sidebar, so a table keeps its colour on every map.
  // Empty tables are skipped so they don't use up a colour (there are only seven).
  const colorOf = useMemo(() => {
    const order = new Map(
      itemTypes.filter((t) => t.item_count > 0).map((t, i) => [t.slug, i] as const)
    )
    return (slug: string) => TABLE_COLORS[(order.get(slug) ?? 0) % TABLE_COLORS.length]
  }, [itemTypes])

  const [hiddenTables, setHiddenTables] = useState<Set<string>>(new Set())
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [hoverId, setHoverId] = useState<string | null>(null)
  const [suspectsOnly, setSuspectsOnly] = useState(false)
  const [find, setFind] = useState('')

  useEffect(() => {
    setSelectedId(focusParam ? (graph?.focus ?? null) : null)
  }, [focusParam, graph?.focus])

  const positions = useMemo(() => {
    if (!graph) return new Map<string, Point>()
    const groupOf = new Map(graph.tables.map((t, i) => [t.slug, i]))
    return layoutGraph(
      graph.nodes.map((n) => ({
        id: n.id,
        group: groupOf.get(n.type_slug) ?? 0,
        fixed: n.id === graph.focus,
      })),
      graph.edges,
      graph.tables.length
    )
  }, [graph])

  const nodeById = useMemo(() => new Map(graph?.nodes.map((n) => [n.id, n]) ?? []), [graph])
  const visibleNodes = useMemo(
    () => graph?.nodes.filter((n) => !hiddenTables.has(n.type_slug)) ?? [],
    [graph, hiddenTables]
  )
  const visibleEdges = useMemo(
    () =>
      graph?.edges.filter((e) => {
        const s = nodeById.get(e.source)
        const t = nodeById.get(e.target)
        return s && t && !hiddenTables.has(s.type_slug) && !hiddenTables.has(t.type_slug)
      }) ?? [],
    [graph, nodeById, hiddenTables]
  )

  // What to emphasise: the hovered or selected record and its neighbours,
  // records matching the find box, or every suspect link.
  const emphasis = useMemo(() => {
    const term = find.trim().toLowerCase()
    // The record the map is centred on is selected to begin with, but doesn't dim the rest
    const anchor = hoverId ?? (selectedId === graph?.focus ? null : selectedId)
    if (term.length >= 2) {
      const ids = new Set(
        visibleNodes
          .filter(
            (n) => n.item_code.toLowerCase().includes(term) || n.label.toLowerCase().includes(term)
          )
          .map((n) => n.id)
      )
      return { nodes: ids, edges: new Set<string>() }
    }
    if (suspectsOnly) {
      const edges = visibleEdges.filter((e) => e.is_suspect)
      return {
        nodes: new Set(edges.flatMap((e) => [e.source, e.target])),
        edges: new Set(edges.map((e) => e.id)),
      }
    }
    if (anchor) {
      const edges = visibleEdges.filter((e) => e.source === anchor || e.target === anchor)
      return {
        nodes: new Set([anchor, ...edges.flatMap((e) => [e.source, e.target])]),
        edges: new Set(edges.map((e) => e.id)),
      }
    }
    return null
  }, [find, hoverId, selectedId, suspectsOnly, visibleNodes, visibleEdges, graph?.focus])

  // ---------------------------------------------------------------- Pan and zoom
  const svgRef = useRef<SVGSVGElement>(null)
  const [view, setView] = useState<View>({ k: 1, x: 0, y: 0 })
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null)

  const fit = useCallback(() => {
    const svg = svgRef.current
    if (!svg || positions.size === 0) return
    const { width, height } = svg.getBoundingClientRect()
    const box = bounds(positions.values(), 60)
    const k = Math.min(width / box.width, height / box.height, 2.2)
    setView({
      k,
      x: width / 2 - (box.x + box.width / 2) * k,
      y: height / 2 - (box.y + box.height / 2) * k,
    })
  }, [positions])

  useEffect(() => {
    fit()
  }, [fit])

  const zoomAt = useCallback((factor: number, cx?: number, cy?: number) => {
    const svg = svgRef.current
    if (!svg) return
    const rect = svg.getBoundingClientRect()
    const px = cx ?? rect.width / 2
    const py = cy ?? rect.height / 2
    setView((v) => {
      const k = Math.min(6, Math.max(0.15, v.k * factor))
      const f = k / v.k
      return { k, x: px - (px - v.x) * f, y: py - (py - v.y) * f }
    })
  }, [])

  // React's wheel handler is passive, so attach one that can stop the page scrolling
  useEffect(() => {
    const svg = svgRef.current
    if (!svg) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const rect = svg.getBoundingClientRect()
      zoomAt(Math.exp(-e.deltaY * 0.0015), e.clientX - rect.left, e.clientY - rect.top)
    }
    svg.addEventListener('wheel', onWheel, { passive: false })
    return () => svg.removeEventListener('wheel', onWheel)
  }, [zoomAt, graph])

  const openRecord = (node: GraphNode) => navigate(`/t/${node.type_slug}?item=${node.id}`)
  const centreOn = (node: GraphNode) => {
    const next = new URLSearchParams()
    next.set('focus', node.id)
    next.set('depth', String(depth))
    setSearchParams(next)
  }
  const setDepth = (d: number) => {
    const next = new URLSearchParams(searchParams)
    next.set('depth', String(d))
    setSearchParams(next)
  }

  const selected = selectedId ? nodeById.get(selectedId) : undefined
  const focusNode = graph?.focus ? nodeById.get(graph.focus) : undefined
  const showAllLabels = visibleNodes.length <= 45 || view.k >= 1.4

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 py-4 border-b flex items-center justify-between gap-4 shrink-0">
        <div className="min-w-0">
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <Network className="h-5 w-5" />
            Relationship map
          </h2>
          <p className="text-sm text-muted-foreground truncate">
            {focusNode ? (
              <>
                Everything within {depth} {depth === 1 ? 'link' : 'links'} of{' '}
                <span className="font-mono">{focusNode.item_code}</span> {focusNode.label}
              </>
            ) : (
              'Every record and how it links to the others, across all tables.'
            )}
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {focusParam && (
            <>
              <span className="text-sm text-muted-foreground">Links out</span>
              <div className="flex rounded-md border overflow-hidden">
                {DEPTHS.map((d) => (
                  <button
                    key={d}
                    className={cn(
                      'px-2.5 py-1 text-sm',
                      d === depth ? 'bg-accent text-accent-foreground' : 'hover:bg-accent/50'
                    )}
                    onClick={() => setDepth(d)}
                    aria-pressed={d === depth}
                  >
                    {d}
                  </button>
                ))}
              </div>
              <Button variant="outline" size="sm" onClick={() => setSearchParams({})}>
                Whole product
              </Button>
            </>
          )}
          <Input
            className="w-48 h-8"
            placeholder="Find a record…"
            value={find}
            onChange={(e) => setFind(e.target.value)}
            aria-label="Find a record on the map"
          />
        </div>
      </div>

      <div className="flex-1 flex overflow-hidden">
        <div className="flex-1 relative">
          {isLoading ? (
            <p className="p-6 text-muted-foreground animate-pulse">Drawing the map…</p>
          ) : error ? (
            <p className="p-6 text-destructive-foreground">
              Couldn't load the map: {(error as Error).message}
            </p>
          ) : graph && graph.nodes.length === 0 ? (
            <div className="m-6 rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground">
              No records yet. Add records with link columns and they appear here.
            </div>
          ) : (
            <>
              <svg
                ref={svgRef}
                className="w-full h-full touch-none select-none cursor-grab active:cursor-grabbing"
                style={{ background: SURFACE }}
                role="img"
                aria-label="Relationship map"
                onPointerDown={(e) => {
                  ;(e.target as Element).setPointerCapture?.(e.pointerId)
                  drag.current = {
                    x: e.clientX,
                    y: e.clientY,
                    vx: view.x,
                    vy: view.y,
                    moved: false,
                  }
                }}
                onPointerMove={(e) => {
                  const d = drag.current
                  if (!d) return
                  const dx = e.clientX - d.x
                  const dy = e.clientY - d.y
                  if (Math.abs(dx) + Math.abs(dy) > 3) d.moved = true
                  if (d.moved) setView((v) => ({ ...v, x: d.vx + dx, y: d.vy + dy }))
                }}
                onPointerUp={(e) => {
                  const d = drag.current
                  drag.current = null
                  if (d && !d.moved && e.target === svgRef.current) setSelectedId(null)
                }}
              >
                <defs>
                  <marker
                    id="arrow"
                    viewBox="0 0 10 10"
                    refX="10"
                    refY="5"
                    markerWidth="5"
                    markerHeight="5"
                    orient="auto-start-reverse"
                  >
                    <path d="M 0 0 L 10 5 L 0 10 z" fill={EDGE} />
                  </marker>
                  <marker
                    id="arrow-suspect"
                    viewBox="0 0 10 10"
                    refX="10"
                    refY="5"
                    markerWidth="4"
                    markerHeight="4"
                    orient="auto-start-reverse"
                  >
                    <path d="M 0 0 L 10 5 L 0 10 z" fill={SUSPECT} />
                  </marker>
                </defs>
                <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
                  {/* Plain links first, suspect links on top */}
                  {[false, true].map((suspectLayer) =>
                    visibleEdges
                      .filter((e) => e.is_suspect === suspectLayer)
                      .map((e) => (
                        <EdgeLine
                          key={e.id}
                          edge={e}
                          from={positions.get(e.source)}
                          to={positions.get(e.target)}
                          radius={nodeRadius(nodeById.get(e.target), graph?.focus)}
                          dimmed={!!emphasis && !emphasis.edges.has(e.id)}
                          strong={!!emphasis?.edges.has(e.id)}
                          scale={view.k}
                          sourceCode={nodeById.get(e.source)?.item_code ?? ''}
                          targetCode={nodeById.get(e.target)?.item_code ?? ''}
                        />
                      ))
                  )}
                  {visibleNodes.map((n) => {
                    const p = positions.get(n.id)
                    if (!p) return null
                    const r = nodeRadius(n, graph?.focus)
                    const isEmph = emphasis?.nodes.has(n.id) ?? false
                    const dim = !!emphasis && !isEmph
                    const showLabel =
                      showAllLabels || isEmph || n.id === graph?.focus || n.suspect_links > 0
                    return (
                      <g
                        key={n.id}
                        transform={`translate(${p.x},${p.y})`}
                        className="cursor-pointer"
                        opacity={dim ? 0.18 : 1}
                        onPointerDown={(e) => e.stopPropagation()}
                        onPointerEnter={() => setHoverId(n.id)}
                        onPointerLeave={() => setHoverId((h) => (h === n.id ? null : h))}
                        onClick={() => setSelectedId(n.id)}
                        onDoubleClick={() => openRecord(n)}
                      >
                        <title>
                          {`${n.item_code} Rev ${n.revision}: ${n.label}`}
                          {n.suspect_links > 0 ? ` (${n.suspect_links} suspect)` : ''}
                        </title>
                        {n.suspect_links > 0 && (
                          <circle r={r + 4} fill="none" stroke={SUSPECT} strokeWidth={2} />
                        )}
                        {n.id === selectedId && (
                          <circle
                            r={r + (n.suspect_links > 0 ? 8 : 4)}
                            fill="none"
                            stroke="white"
                            strokeWidth={1.5}
                          />
                        )}
                        <circle
                          r={r}
                          fill={colorOf(n.type_slug)}
                          fillOpacity={n.lifecycle_state === 'Draft' ? 0.45 : 1}
                          stroke={colorOf(n.type_slug)}
                          strokeWidth={2}
                        />
                        {showLabel && (
                          <text
                            y={r + 11 / Math.max(view.k, 0.6)}
                            textAnchor="middle"
                            fontSize={11 / Math.max(view.k, 0.6)}
                            fill="oklch(0.9 0 0)"
                            paintOrder="stroke"
                            stroke={SURFACE}
                            strokeWidth={3 / Math.max(view.k, 0.6)}
                            className="font-mono pointer-events-none"
                          >
                            {n.item_code}
                          </text>
                        )}
                      </g>
                    )
                  })}
                </g>
              </svg>
              <div className="absolute left-4 bottom-4 flex flex-col gap-1">
                <Button
                  variant="outline"
                  size="icon"
                  className="h-8 w-8"
                  onClick={() => zoomAt(1.3)}
                  aria-label="Zoom in"
                >
                  <Plus className="h-4 w-4" />
                </Button>
                <Button
                  variant="outline"
                  size="icon"
                  className="h-8 w-8"
                  onClick={() => zoomAt(1 / 1.3)}
                  aria-label="Zoom out"
                >
                  <Minus className="h-4 w-4" />
                </Button>
                <Button
                  variant="outline"
                  size="icon"
                  className="h-8 w-8"
                  onClick={fit}
                  aria-label="Fit to screen"
                >
                  <Maximize2 className="h-4 w-4" />
                </Button>
              </div>
              <p className="absolute right-4 bottom-3 text-xs text-muted-foreground">
                Drag to move, scroll to zoom. Click a record for its links, double-click to open it.
              </p>
            </>
          )}
        </div>

        {/* Side panel: legend, suspects, and the selected record */}
        <aside className="w-80 border-l bg-card flex flex-col shrink-0">
          <div className="flex-1 overflow-y-auto">
            <div className="p-4 space-y-5">
              {graph && (
                <section>
                  <h3 className="text-xs font-medium uppercase text-muted-foreground mb-2">
                    Tables
                  </h3>
                  <div className="space-y-0.5">
                    {graph.tables.map((t) => {
                      const Icon = tableIcon(t.icon)
                      const hidden = hiddenTables.has(t.slug)
                      return (
                        <button
                          key={t.slug}
                          className={cn(
                            'w-full flex items-center gap-2 px-2 py-1 rounded-md text-sm hover:bg-accent/50',
                            hidden && 'opacity-40'
                          )}
                          onClick={() =>
                            setHiddenTables((prev) => {
                              const next = new Set(prev)
                              if (next.has(t.slug)) next.delete(t.slug)
                              else next.add(t.slug)
                              return next
                            })
                          }
                          aria-pressed={!hidden}
                          title={hidden ? `Show ${t.name}` : `Hide ${t.name}`}
                        >
                          <span
                            className="h-3 w-3 rounded-full shrink-0"
                            style={{ background: colorOf(t.slug) }}
                          />
                          <Icon className="h-3.5 w-3.5 text-muted-foreground" />
                          <span className="flex-1 text-left">{t.name}</span>
                          <span className="text-xs text-muted-foreground tabular-nums">
                            {t.record_count}
                          </span>
                        </button>
                      )
                    })}
                  </div>
                  <p className="mt-2 text-xs text-muted-foreground">
                    Solid dots are In Review or Released; faded dots are Drafts.
                  </p>
                  {graph.truncated && (
                    <p className="mt-2 text-xs text-warning">
                      Showing the first {graph.nodes.length} records only.
                    </p>
                  )}
                </section>
              )}

              {graph && (
                <section>
                  <button
                    className={cn(
                      'w-full rounded-md border p-3 text-left transition-colors',
                      graph.suspect_count > 0 ? 'hover:bg-warning/10' : 'cursor-default',
                      suspectsOnly && 'border-warning bg-warning/10'
                    )}
                    disabled={graph.suspect_count === 0}
                    onClick={() => setSuspectsOnly((s) => !s)}
                    aria-pressed={suspectsOnly}
                  >
                    <div className="flex items-center gap-2 text-sm font-medium">
                      <AlertTriangle
                        className={cn(
                          'h-4 w-4',
                          graph.suspect_count > 0 ? 'text-warning' : 'text-muted-foreground'
                        )}
                      />
                      {graph.suspect_count === 0
                        ? 'No suspect links'
                        : `${graph.suspect_count} suspect ${graph.suspect_count === 1 ? 'link' : 'links'}`}
                    </div>
                    {graph.suspect_count > 0 && (
                      <p className="mt-1 text-xs text-muted-foreground">
                        {suspectsOnly
                          ? 'Showing only records with suspect links. Click again to show everything.'
                          : 'Records that changed after something linked to them. Click to pick them out.'}
                      </p>
                    )}
                  </button>
                </section>
              )}

              {selected ? (
                <SelectedRecord
                  node={selected}
                  edges={graph?.edges ?? []}
                  nodeById={nodeById}
                  isFocus={selected.id === graph?.focus}
                  onOpen={() => openRecord(selected)}
                  onCentre={() => centreOn(selected)}
                  onSelect={setSelectedId}
                />
              ) : (
                graph && (
                  <p className="text-sm text-muted-foreground">
                    Click a record on the map to see what it links to and what uses it.
                  </p>
                )
              )}
            </div>
          </div>
        </aside>
      </div>
    </div>
  )
}

function nodeRadius(node: GraphNode | undefined, focus: string | null | undefined) {
  if (!node) return 6
  return node.id === focus ? 11 : 6
}

function EdgeLine({
  edge,
  from,
  to,
  radius,
  dimmed,
  strong,
  scale,
  sourceCode,
  targetCode,
}: {
  edge: GraphEdge
  from?: Point
  to?: Point
  radius: number
  dimmed: boolean
  strong: boolean
  scale: number
  sourceCode: string
  targetCode: string
}) {
  if (!from || !to) return null
  // Stop the line at the target's edge so the arrowhead shows
  const dx = to.x - from.x
  const dy = to.y - from.y
  const d = Math.sqrt(dx * dx + dy * dy) || 1
  const gap = radius + (edge.is_suspect ? 6 : 2)
  const x2 = to.x - (dx / d) * gap
  const y2 = to.y - (dy / d) * gap
  const width = (edge.is_suspect ? 2.5 : strong ? 1.6 : 1) / Math.max(scale, 0.5)
  return (
    <line
      x1={from.x}
      y1={from.y}
      x2={x2}
      y2={y2}
      stroke={edge.is_suspect ? SUSPECT : strong ? 'oklch(0.8 0 0)' : EDGE}
      strokeWidth={width}
      strokeDasharray={edge.is_suspect ? `${6 / scale} ${4 / scale}` : undefined}
      strokeOpacity={dimmed ? 0.08 : edge.is_suspect || strong ? 1 : 0.45}
      markerEnd={edge.is_suspect ? 'url(#arrow-suspect)' : strong ? 'url(#arrow)' : undefined}
    >
      <title>
        {`${sourceCode} → ${edge.field_name} → ${targetCode}`}
        {edge.is_suspect ? ' (suspect: the target changed after this link was made)' : ''}
      </title>
    </line>
  )
}

function SelectedRecord({
  node,
  edges,
  nodeById,
  isFocus,
  onOpen,
  onCentre,
  onSelect,
}: {
  node: GraphNode
  edges: GraphEdge[]
  nodeById: Map<string, GraphNode>
  isFocus: boolean
  onOpen: () => void
  onCentre: () => void
  onSelect: (id: string) => void
}) {
  const outbound = edges.filter((e) => e.source === node.id)
  const inbound = edges.filter((e) => e.target === node.id)
  return (
    <section className="space-y-3">
      <div>
        <div className="flex items-center gap-2 flex-wrap">
          <span className="font-mono font-medium">{node.item_code}</span>
          <Badge variant="outline" className="text-xs">
            Rev {node.revision}
          </Badge>
          <LifecycleBadge state={node.lifecycle_state} />
        </div>
        <p className="text-sm text-muted-foreground mt-1">{node.label}</p>
      </div>
      <div className="flex gap-2">
        <Button size="sm" onClick={onOpen}>
          <ExternalLink className="h-3.5 w-3.5 mr-1" />
          Open record
        </Button>
        {!isFocus && (
          <Button size="sm" variant="outline" onClick={onCentre}>
            <Crosshair className="h-3.5 w-3.5 mr-1" />
            Centre map here
          </Button>
        )}
      </div>
      <LinkList
        title="Links to"
        icon={<ArrowRight className="h-3 w-3" />}
        edges={outbound}
        other={(e) => nodeById.get(e.target)}
        onSelect={onSelect}
      />
      <LinkList
        title="Used by"
        icon={<ArrowLeft className="h-3 w-3" />}
        edges={inbound}
        other={(e) => nodeById.get(e.source)}
        onSelect={onSelect}
      />
    </section>
  )
}

function LinkList({
  title,
  icon,
  edges,
  other,
  onSelect,
}: {
  title: string
  icon: React.ReactNode
  edges: GraphEdge[]
  other: (e: GraphEdge) => GraphNode | undefined
  onSelect: (id: string) => void
}) {
  if (edges.length === 0) return null
  return (
    <div>
      <h4 className="text-xs font-medium uppercase text-muted-foreground mb-1 flex items-center gap-1">
        {icon}
        {title} ({edges.length})
      </h4>
      <div className="space-y-0.5">
        {edges.map((e) => {
          const n = other(e)
          if (!n) return null
          return (
            <button
              key={e.id}
              className={cn(
                'w-full flex items-center gap-2 px-2 py-1 rounded-md text-sm text-left hover:bg-accent/50',
                e.is_suspect && 'ring-1 ring-warning'
              )}
              onClick={() => onSelect(n.id)}
            >
              {e.is_suspect && <AlertTriangle className="h-3.5 w-3.5 text-warning shrink-0" />}
              <span className="font-mono shrink-0">{n.item_code}</span>
              <span className="truncate text-muted-foreground flex-1">{n.label}</span>
              <span className="text-xs text-muted-foreground shrink-0">{e.field_name}</span>
            </button>
          )
        })}
      </div>
    </div>
  )
}
