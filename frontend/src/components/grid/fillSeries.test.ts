import { describe, expect, it } from 'vitest'
import { fillSeries } from './fillSeries'

describe('fillSeries', () => {
  it('copies a single number and continues a trend from two or more', () => {
    expect(fillSeries([5], 3, 'number')).toEqual([5, 5, 5])
    expect(fillSeries([1, 2], 3, 'number')).toEqual([3, 4, 5])
    expect(fillSeries([0.1, 0.2], 2, 'number')).toEqual([0.3, 0.4])
  })

  it('counts on text ending in a number, keeping the padding and step', () => {
    expect(fillSeries(['PRT-001'], 3, 'text')).toEqual(['PRT-002', 'PRT-003', 'PRT-004'])
    expect(fillSeries(['A-10', 'A-20'], 2, 'text')).toEqual(['A-30', 'A-40'])
    expect(fillSeries(['M8x20 mm'], 1, 'text')).toEqual(['M8x21 mm'])
  })

  it('repeats text when the pattern would break', () => {
    expect(fillSeries(['A-1', 'B-2'], 2, 'text')).toEqual(['A-1', 'B-2'])
    expect(fillSeries(['X-2', 'X-1'], 3, 'text')).toEqual(['X-2', 'X-1', 'X-2'])
    expect(fillSeries(['Pump'], 2, 'text')).toEqual(['Pump', 'Pump'])
  })

  it('counts dates a day at a time or by their step', () => {
    expect(fillSeries(['2027-02-27'], 3, 'date')).toEqual([
      '2027-02-28',
      '2027-03-01',
      '2027-03-02',
    ])
    expect(fillSeries(['2027-01-01', '2027-01-08'], 1, 'date')).toEqual(['2027-01-15'])
  })

  it('repeats choices and returns nothing for no cells', () => {
    expect(fillSeries(['Open', 'Closed'], 3, 'enum')).toEqual(['Open', 'Closed', 'Open'])
    expect(fillSeries([], 3, 'number')).toEqual([])
    expect(fillSeries([1], 0, 'number')).toEqual([])
  })
})
