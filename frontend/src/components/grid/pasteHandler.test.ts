import { describe, expect, it } from 'vitest'
import type { FieldDefinition } from '@/api/types'
import { parseClipboardTable, pastedValue } from './pasteHandler'

const field = (data_type: string, config: Record<string, unknown> = {}) =>
  ({ key: 'k', name: 'K', data_type, config }) as unknown as FieldDefinition

describe('parseClipboardTable', () => {
  it('splits Excel clipboard text into rows and cells', () => {
    expect(parseClipboardTable('a\tb\r\nc\td\r\n')).toEqual([
      ['a', 'b'],
      ['c', 'd'],
    ])
  })

  it('keeps tabs, newlines and quotes inside quoted cells', () => {
    expect(parseClipboardTable('"two\nlines"\t"say ""hi"""\n')).toEqual([
      ['two\nlines', 'say "hi"'],
    ])
  })

  it('keeps a trailing empty cell', () => {
    expect(parseClipboardTable('a\t')).toEqual([['a', '']])
  })
})

describe('pastedValue', () => {
  it('reads numbers with thousands separators but never a decimal comma', () => {
    expect(pastedValue('1,234.5', field('number'))).toBe(1234.5)
    expect(pastedValue('2,5', field('number'))).toBe('2,5')
    expect(pastedValue(' 42 ', field('number'))).toBe(42)
  })

  it('reads yes/no words and matches choices case-insensitively', () => {
    expect(pastedValue('Yes', field('boolean'))).toBe(true)
    expect(pastedValue('n', field('boolean'))).toBe(false)
    expect(pastedValue('maybe', field('boolean'))).toBe('maybe')
    expect(pastedValue('open', field('enum', { options: ['Open', 'Closed'] }))).toBe('Open')
  })

  it('turns blank cells into null', () => {
    expect(pastedValue('   ', field('text'))).toBeNull()
  })
})
