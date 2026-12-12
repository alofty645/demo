/**
 * What the fill handle (and Ctrl+D) writes below a block of cells, following
 * Excel's rules for one column:
 *
 * - Numbers: one cell copies; two or more continue the trend (1, 2 → 3, 4).
 * - Text ending in a number ("PRT-001"): counts on, keeping the padding
 *   (PRT-002, PRT-003); two or more cells keep their step (A-10, A-20 → A-30).
 * - Dates: one cell counts on a day at a time; two or more keep their step in days.
 * - Anything else (choices, yes/no, plain text, mixed or blank cells): the
 *   block repeats.
 */
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/
const DAY = 86_400_000

export function fillSeries(source: unknown[], count: number, dataType: string): unknown[] {
  if (count <= 0 || source.length === 0) return []
  const repeat = () => Array.from({ length: count }, (_, i) => source[i % source.length])

  if (dataType === 'number' || dataType === 'unit_number') {
    const nums = source.map(toNumber)
    if (nums.length < 2 || nums.some((n) => n === null)) return repeat()
    const values = nums as number[]
    const step = (values[values.length - 1] - values[0]) / (values.length - 1)
    const decimals = Math.max(...values.map(decimalPlaces), decimalPlaces(step))
    const last = values[values.length - 1]
    return Array.from({ length: count }, (_, i) => round(last + step * (i + 1), decimals))
  }

  if (dataType === 'date') {
    const days = source.map((v) =>
      typeof v === 'string' && ISO_DATE.test(v) ? Date.parse(`${v}T00:00:00Z`) / DAY : null
    )
    if (days.some((d) => d === null)) return repeat()
    const values = days as number[]
    const step =
      values.length === 1 ? 1 : (values[values.length - 1] - values[0]) / (values.length - 1)
    if (!Number.isInteger(step)) return repeat()
    const last = values[values.length - 1]
    return Array.from({ length: count }, (_, i) =>
      new Date((last + step * (i + 1)) * DAY).toISOString().slice(0, 10)
    )
  }

  if (dataType === 'text') {
    const parts = source.map((v) => (typeof v === 'string' ? TRAILING_NUMBER.exec(v) : null))
    if (parts.some((p) => p === null)) return repeat()
    const matches = parts as RegExpExecArray[]
    const [, prefix, , suffix] = matches[0]
    if (matches.some((m) => m[1] !== prefix || m[3] !== suffix)) return repeat()
    const numbers = matches.map((m) => Number(m[2]))
    const step =
      numbers.length === 1 ? 1 : (numbers[numbers.length - 1] - numbers[0]) / (numbers.length - 1)
    if (!Number.isInteger(step)) return repeat()
    const width = matches[matches.length - 1][2].length
    const last = numbers[numbers.length - 1]
    const out: string[] = []
    for (let i = 1; i <= count; i++) {
      const n = last + step * i
      // Counting down past zero would lose the pattern; repeat instead
      if (n < 0) return repeat()
      out.push(`${prefix}${String(n).padStart(width, '0')}${suffix}`)
    }
    return out
  }

  return repeat()
}

/** Prefix, digits, and a short non-digit suffix: "PRT-001", "Rev 2", "M8x20 mm". */
const TRAILING_NUMBER = /^(.*?)(\d+)(\D{0,8})$/

function toNumber(v: unknown): number | null {
  if (typeof v === 'number' && Number.isFinite(v)) return v
  return null
}

function decimalPlaces(n: number): number {
  if (!Number.isFinite(n)) return 0
  const s = String(n)
  const dot = s.indexOf('.')
  return dot === -1 ? 0 : Math.min(s.length - dot - 1, 10)
}

function round(n: number, decimals: number): number {
  const f = 10 ** decimals
  return Math.round(n * f) / f
}
