/**
 * A small .xlsx writer: one sheet, typed cells (text, numbers, dates, yes/no),
 * fills, bold, number formats with units, column widths, frozen panes and an
 * autofilter on the header row. Written by hand (an uncompressed zip of the
 * SpreadsheetML parts) so the app needs no spreadsheet library.
 */

export interface XlsxStyle {
  bold?: boolean
  /** ARGB, e.g. FFF4C7C3 */
  fill?: string | null
  /** 'date', or a unit shown after the number ("kg"), or undefined for General */
  format?: 'date' | { unit: string } | null
  italic?: boolean
}

export type XlsxValue = string | number | boolean | Date | null

export interface XlsxCell {
  value: XlsxValue
  style?: XlsxStyle
}

export interface XlsxSheet {
  name: string
  columns: { header: string; width: number }[]
  rows: XlsxCell[][]
  /** Columns kept in view when scrolling right */
  frozenColumns?: number
}

const esc = (s: string) =>
  s
    // Characters XML 1.0 can't hold
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F]/g, '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')

function colName(i: number): string {
  let s = ''
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) {
    s = String.fromCharCode(65 + ((n - 1) % 26)) + s
  }
  return s
}

/** Days since 1899-12-30, Excel's date serial. */
function excelDate(d: Date): number {
  return (
    (Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) - Date.UTC(1899, 11, 30)) /
    86400000
  )
}

class Styles {
  private xfs: string[] = []
  private index = new Map<string, number>()
  private fills: string[] = ['none', 'gray125']
  private numFmts: { id: number; code: string }[] = []

  constructor() {
    this.get({}) // style 0: default
  }

  get(style: XlsxStyle): number {
    const key = JSON.stringify(style)
    const hit = this.index.get(key)
    if (hit != null) return hit
    let fillId = 0
    if (style.fill) {
      const i = this.fills.indexOf(style.fill)
      fillId = i >= 0 ? i : this.fills.push(style.fill) - 1
    }
    const fontId = (style.bold ? 1 : 0) + (style.italic ? 2 : 0)
    let numFmtId = 0
    if (style.format === 'date') numFmtId = this.fmt('yyyy-mm-dd')
    else if (style.format && typeof style.format === 'object') {
      numFmtId = this.fmt(`#,##0.###" ${style.format.unit.replace(/"/g, '')}"`)
    }
    const xf =
      `<xf numFmtId="${numFmtId}" fontId="${fontId}" fillId="${fillId}" borderId="0" xfId="0"` +
      `${numFmtId ? ' applyNumberFormat="1"' : ''}${fontId ? ' applyFont="1"' : ''}${fillId ? ' applyFill="1"' : ''}/>`
    const i = this.xfs.push(xf) - 1
    this.index.set(key, i)
    return i
  }

  private fmt(code: string): number {
    const hit = this.numFmts.find((f) => f.code === code)
    if (hit) return hit.id
    const id = 164 + this.numFmts.length
    this.numFmts.push({ id, code })
    return id
  }

  xml(): string {
    const fill = (f: string) =>
      f === 'none' || f === 'gray125'
        ? `<fill><patternFill patternType="${f}"/></fill>`
        : `<fill><patternFill patternType="solid"><fgColor rgb="${f}"/><bgColor indexed="64"/></patternFill></fill>`
    const font = (b: boolean, i: boolean) =>
      `<font>${b ? '<b/>' : ''}${i ? '<i/>' : ''}<sz val="11"/><name val="Calibri"/><family val="2"/></font>`
    return (
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
      `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
      (this.numFmts.length
        ? `<numFmts count="${this.numFmts.length}">${this.numFmts
            .map((f) => `<numFmt numFmtId="${f.id}" formatCode="${esc(f.code)}"/>`)
            .join('')}</numFmts>`
        : '') +
      `<fonts count="4">${font(false, false)}${font(true, false)}${font(false, true)}${font(true, true)}</fonts>` +
      `<fills count="${this.fills.length}">${this.fills.map(fill).join('')}</fills>` +
      `<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>` +
      `<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>` +
      `<cellXfs count="${this.xfs.length}">${this.xfs.join('')}</cellXfs>` +
      `<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>` +
      `</styleSheet>`
    )
  }
}

function sheetXml(sheet: XlsxSheet, styles: Styles): string {
  const header: XlsxCell[] = sheet.columns.map((c) => ({
    value: c.header,
    style: { bold: true, fill: 'FFD9D9D9' },
  }))
  const all = [header, ...sheet.rows]
  const rowsXml = all
    .map((cells, r) => {
      const cs = cells
        .map((cell, c) => {
          const ref = `${colName(c)}${r + 1}`
          const s = cell.style ? styles.get(cell.style) : 0
          const sAttr = s ? ` s="${s}"` : ''
          const v = cell.value
          if (v == null || v === '') return s ? `<c r="${ref}"${sAttr}/>` : ''
          if (typeof v === 'number') {
            return Number.isFinite(v) ? `<c r="${ref}"${sAttr}><v>${v}</v></c>` : ''
          }
          if (typeof v === 'boolean') return `<c r="${ref}"${sAttr} t="b"><v>${v ? 1 : 0}</v></c>`
          if (v instanceof Date) return `<c r="${ref}"${sAttr}><v>${excelDate(v)}</v></c>`
          return `<c r="${ref}"${sAttr} t="inlineStr"><is><t xml:space="preserve">${esc(String(v))}</t></is></c>`
        })
        .join('')
      return `<row r="${r + 1}">${cs}</row>`
    })
    .join('')
  const lastCol = colName(Math.max(sheet.columns.length - 1, 0))
  const frozen = sheet.frozenColumns ?? 0
  const pane = `<pane ${frozen ? `xSplit="${frozen}" ` : ''}ySplit="1" topLeftCell="${colName(frozen)}2" activePane="${frozen ? 'bottomRight' : 'bottomLeft'}" state="frozen"/>`
  return (
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
    `<sheetViews><sheetView workbookViewId="0">${pane}</sheetView></sheetViews>` +
    `<sheetFormatPr defaultRowHeight="15"/>` +
    `<cols>${sheet.columns
      .map(
        (c, i) =>
          `<col min="${i + 1}" max="${i + 1}" width="${c.width.toFixed(1)}" customWidth="1"/>`
      )
      .join('')}</cols>` +
    `<sheetData>${rowsXml}</sheetData>` +
    `<autoFilter ref="A1:${lastCol}${all.length}"/>` +
    `</worksheet>`
  )
}

/** The workbook as a Blob, ready to download. */
export function buildXlsx(sheet: XlsxSheet): Blob {
  const styles = new Styles()
  const sheetName = esc(sheet.name.replace(/[[\]:*?/\\]/g, ' ').slice(0, 31) || 'Sheet1')
  const ws = sheetXml(sheet, styles)
  const files: [string, string][] = [
    [
      '[Content_Types].xml',
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>`,
    ],
    [
      '_rels/.rels',
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
    ],
    [
      'xl/workbook.xml',
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="${sheetName}" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'${sheetName.replace(/'/g, "''")}'!$A$1:$${colName(Math.max(sheet.columns.length - 1, 0))}$${sheet.rows.length + 1}</definedName></definedNames></workbook>`,
    ],
    [
      'xl/_rels/workbook.xml.rels',
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`,
    ],
    ['xl/worksheets/sheet1.xml', ws],
    ['xl/styles.xml', styles.xml()],
  ]
  return new Blob([zip(files)], {
    type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  })
}

// --- A minimal zip (stored, no compression) -------------------------------

const CRC_TABLE = (() => {
  const t = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    t[n] = c >>> 0
  }
  return t
})()

function crc32(data: Uint8Array): number {
  let c = 0xffffffff
  for (let i = 0; i < data.length; i++) c = CRC_TABLE[(c ^ data[i]) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function zip(files: [string, string][]): Uint8Array<ArrayBuffer> {
  const enc = new TextEncoder()
  const parts: Uint8Array[] = []
  const central: Uint8Array[] = []
  let offset = 0
  for (const [name, text] of files) {
    const nameBytes = enc.encode(name)
    const data = enc.encode(text)
    const crc = crc32(data)
    const local = new DataView(new ArrayBuffer(30))
    local.setUint32(0, 0x04034b50, true)
    local.setUint16(4, 20, true)
    local.setUint16(6, 0x0800, true) // UTF-8 names
    local.setUint16(8, 0, true) // stored
    local.setUint32(14, crc, true)
    local.setUint32(18, data.length, true)
    local.setUint32(22, data.length, true)
    local.setUint16(26, nameBytes.length, true)
    parts.push(new Uint8Array(local.buffer), nameBytes, data)

    const dir = new DataView(new ArrayBuffer(46))
    dir.setUint32(0, 0x02014b50, true)
    dir.setUint16(4, 20, true)
    dir.setUint16(6, 20, true)
    dir.setUint16(8, 0x0800, true)
    dir.setUint32(16, crc, true)
    dir.setUint32(20, data.length, true)
    dir.setUint32(24, data.length, true)
    dir.setUint16(28, nameBytes.length, true)
    dir.setUint32(42, offset, true)
    central.push(new Uint8Array(dir.buffer), nameBytes)
    offset += 30 + nameBytes.length + data.length
  }
  const centralSize = central.reduce((n, p) => n + p.length, 0)
  const end = new DataView(new ArrayBuffer(22))
  end.setUint32(0, 0x06054b50, true)
  end.setUint16(8, files.length, true)
  end.setUint16(10, files.length, true)
  end.setUint32(12, centralSize, true)
  end.setUint32(16, offset, true)
  const all = [...parts, ...central, new Uint8Array(end.buffer)]
  const out = new Uint8Array(all.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of all) {
    out.set(p, at)
    at += p.length
  }
  return out
}
