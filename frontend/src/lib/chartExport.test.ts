import { describe, expect, it } from 'vitest'
import { cell, fileName } from './chartExport'

describe('CSV cells', () => {
  it('neutralises text a spreadsheet would run as a formula', () => {
    expect(cell('=1+1')).toBe("'=1+1")
    expect(cell('@SUM(A1)')).toBe("'@SUM(A1)")
    expect(cell('+cmd')).toBe("'+cmd")
    // Starts like a negative number but is a formula
    expect(cell("-2+3+cmd|' /C calc'!A0")).toBe("'-2+3+cmd|' /C calc'!A0")
  })

  it('leaves plain numbers alone and quotes separators', () => {
    expect(cell(-12.5)).toBe('-12.5')
    expect(cell('-3')).toBe('-3')
    expect(cell('1e-5')).toBe('1e-5')
    expect(cell('a,b')).toBe('"a,b"')
    expect(cell('say "hi"')).toBe('"say ""hi"""')
    expect(cell(null)).toBe('')
  })
})

describe('fileName', () => {
  it('keeps letters, digits and dashes', () => {
    expect(fileName('Tests by Assembly (Q3)', 'png')).toBe('tests-by-assembly-q3.png')
    expect(fileName('***', 'csv')).toBe('chart.csv')
  })
})
