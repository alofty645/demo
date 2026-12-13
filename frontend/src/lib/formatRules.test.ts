import { describe, expect, it } from 'vitest'
import type { FormatRule } from '@/api/types'
import { ruleMatches } from './formatRules'

const rule = (r: Partial<FormatRule>) =>
  ({ field_key: 'weight', color: 'red', apply_to: 'cell', ...r }) as FormatRule

describe('ruleMatches', () => {
  const values: Record<string, unknown> = {
    weight: 12,
    limit: 10,
    name: 'Pump housing',
    due: '2027-03-01',
    empty: null,
    ok: true,
  }
  const valueOf = (k: string) => values[k]

  it('compares numbers against a value or another column', () => {
    expect(ruleMatches(rule({ operator: 'gt', value: 10 }), valueOf)).toBe(true)
    expect(ruleMatches(rule({ operator: 'lte', value: 10 }), valueOf)).toBe(false)
    expect(ruleMatches(rule({ operator: 'gt', compare_to: 'limit' }), valueOf)).toBe(true)
  })

  it('compares ISO dates in order', () => {
    expect(
      ruleMatches(rule({ field_key: 'due', operator: 'lt', value: '2027-04-01' }), valueOf)
    ).toBe(true)
  })

  it('handles blank, contains and yes/no', () => {
    expect(ruleMatches(rule({ field_key: 'empty', operator: 'blank' }), valueOf)).toBe(true)
    expect(
      ruleMatches(rule({ field_key: 'name', operator: 'contains', value: 'PUMP' }), valueOf)
    ).toBe(true)
    expect(ruleMatches(rule({ field_key: 'ok', operator: 'eq', value: true }), valueOf)).toBe(true)
  })

  it('never matches an ordered comparison against a blank cell', () => {
    expect(ruleMatches(rule({ field_key: 'empty', operator: 'lt', value: 5 }), valueOf)).toBe(false)
  })
})
