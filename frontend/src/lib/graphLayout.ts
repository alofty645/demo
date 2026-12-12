/**
 * A small force-directed layout for the relationship map: linked records pull
 * together, every record pushes the others away, and records of one table
 * start (and stay loosely) around their own corner of the map. Deterministic,
 * so the same data always draws the same picture.
 */
export interface LayoutNode {
  id: string
  group: number
  /** Held at the centre (the record the map is centred on) */
  fixed?: boolean
}

export interface LayoutEdge {
  source: string
  target: string
}

export interface Point {
  x: number
  y: number
}

export function layoutGraph(
  nodes: LayoutNode[],
  edges: LayoutEdge[],
  groupCount: number
): Map<string, Point> {
  const n = nodes.length
  const result = new Map<string, Point>()
  if (n === 0) return result

  const index = new Map(nodes.map((node, i) => [node.id, i]))
  const xs = new Float64Array(n)
  const ys = new Float64Array(n)
  const vx = new Float64Array(n)
  const vy = new Float64Array(n)

  // Start each table on its own sector of a circle, records spiralled within it
  const spread = Math.sqrt(n) * 40
  const groups = Math.max(groupCount, 1)
  const seen = new Array<number>(groups).fill(0)
  const anchors: Point[] = []
  for (let g = 0; g < groups; g++) {
    const angle = (2 * Math.PI * g) / groups - Math.PI / 2
    anchors.push({ x: Math.cos(angle) * spread * 0.6, y: Math.sin(angle) * spread * 0.6 })
  }
  nodes.forEach((node, i) => {
    if (node.fixed) return
    const k = seen[node.group]++
    const r = 12 * Math.sqrt(k + 1)
    const a = k * 2.399963 // golden angle
    xs[i] = anchors[node.group].x + Math.cos(a) * r
    ys[i] = anchors[node.group].y + Math.sin(a) * r
  })

  const links = edges
    .map((e) => [index.get(e.source), index.get(e.target)] as const)
    .filter(
      (pair): pair is readonly [number, number] => pair[0] !== undefined && pair[1] !== undefined
    )
  const degree = new Float64Array(n)
  for (const [s, t] of links) {
    degree[s]++
    degree[t]++
  }

  const iterations = n > 400 ? 160 : 300
  const linkLength = 46
  const repulsion = 2200
  const groupPull = 0.01
  const centrePull = 0.002
  for (let iter = 0; iter < iterations; iter++) {
    const alpha = 1 - iter / iterations
    // Repulsion between every pair (n is a few hundred at most)
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        let dx = xs[i] - xs[j]
        let dy = ys[i] - ys[j]
        let d2 = dx * dx + dy * dy
        if (d2 < 0.01) {
          dx = ((i * 7919) % 13) - 6 || 1
          dy = ((j * 104729) % 13) - 6 || 1
          d2 = dx * dx + dy * dy
        }
        if (d2 > 160_000) continue
        const f = (repulsion * alpha) / d2
        vx[i] += dx * f
        vy[i] += dy * f
        vx[j] -= dx * f
        vy[j] -= dy * f
      }
    }
    // Links as springs, softer on busy records so hubs don't collapse
    for (const [s, t] of links) {
      const dx = xs[t] - xs[s]
      const dy = ys[t] - ys[s]
      const d = Math.sqrt(dx * dx + dy * dy) || 1
      const f = ((d - linkLength) / d) * 0.5 * alpha
      const ws = 1 / Math.max(1, Math.sqrt(degree[s]))
      const wt = 1 / Math.max(1, Math.sqrt(degree[t]))
      vx[s] += dx * f * ws
      vy[s] += dy * f * ws
      vx[t] -= dx * f * wt
      vy[t] -= dy * f * wt
    }
    // Loose pull towards the table's corner and the middle
    for (let i = 0; i < n; i++) {
      const a = anchors[nodes[i].group]
      vx[i] += (a.x - xs[i]) * groupPull * alpha - xs[i] * centrePull
      vy[i] += (a.y - ys[i]) * groupPull * alpha - ys[i] * centrePull
    }
    for (let i = 0; i < n; i++) {
      if (nodes[i].fixed) {
        xs[i] = 0
        ys[i] = 0
      } else {
        const max = 30
        xs[i] += Math.max(-max, Math.min(max, vx[i]))
        ys[i] += Math.max(-max, Math.min(max, vy[i]))
      }
      vx[i] *= 0.5
      vy[i] *= 0.5
    }
  }

  nodes.forEach((node, i) => result.set(node.id, { x: xs[i], y: ys[i] }))
  return result
}

/** The box around every point, padded, for fitting the map to the screen. */
export function bounds(points: Iterable<Point>, pad = 40) {
  let minX = Infinity
  let minY = Infinity
  let maxX = -Infinity
  let maxY = -Infinity
  for (const p of points) {
    minX = Math.min(minX, p.x)
    minY = Math.min(minY, p.y)
    maxX = Math.max(maxX, p.x)
    maxY = Math.max(maxY, p.y)
  }
  if (!isFinite(minX)) return { x: -100, y: -100, width: 200, height: 200 }
  return {
    x: minX - pad,
    y: minY - pad,
    width: maxX - minX + pad * 2,
    height: maxY - minY + pad * 2,
  }
}
