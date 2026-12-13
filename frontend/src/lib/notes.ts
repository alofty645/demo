import type { RagColor, RagOperator, RagRule } from '@/api/types'

export const RAG_STYLES: Record<
  RagColor,
  { label: string; dot: string; pill: string; bar: string }
> = {
  red: {
    label: 'Red',
    dot: 'bg-red-500',
    pill: 'bg-red-500/15 text-red-300 border-red-500/40',
    bar: 'border-l-red-500',
  },
  amber: {
    label: 'Amber',
    dot: 'bg-amber-500',
    pill: 'bg-amber-500/15 text-amber-300 border-amber-500/40',
    bar: 'border-l-amber-500',
  },
  green: {
    label: 'Green',
    dot: 'bg-emerald-500',
    pill: 'bg-emerald-500/15 text-emerald-300 border-emerald-500/40',
    bar: 'border-l-emerald-500',
  },
}

export const OPERATOR_SYMBOLS: Record<RagOperator, string> = {
  lt: '<',
  lte: '≤',
  gt: '>',
  gte: '≥',
  eq: '=',
  ne: '≠',
}

export function describeRule(rule: RagRule) {
  return `${rule.value} ${OPERATOR_SYMBOLS[rule.operator]} ${rule.threshold.toLocaleString()}`
}

/** Split text into literal parts and `{name}` placeholders, in order. */
export function splitText(text: string): { text: string; name?: string }[] {
  const parts: { text: string; name?: string }[] = []
  const re = /\{\s*([^{}]+?)\s*\}/g
  let last = 0
  for (const m of text.matchAll(re)) {
    if (m.index > last) parts.push({ text: text.slice(last, m.index) })
    parts.push({ text: m[0], name: m[1] })
    last = m.index + m[0].length
  }
  if (last < text.length) parts.push({ text: text.slice(last) })
  return parts
}
