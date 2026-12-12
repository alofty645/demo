import {
  Box,
  Cog,
  Database,
  FileDiff,
  FileSpreadsheet,
  FileText,
  Folder,
  Grid3x3,
  Layers,
  ShieldAlert,
  Table,
  Users,
  type LucideIcon,
} from 'lucide-react'

/**
 * Icons a table can have, by the name stored in `item_types.icon`. Listed
 * explicitly so the bundle carries these few icons, not all of lucide.
 */
export const TABLE_ICONS: Record<string, LucideIcon> = {
  table: Table,
  layers: Layers,
  'shield-alert': ShieldAlert,
  box: Box,
  cog: Cog,
  'file-text': FileText,
  users: Users,
  folder: Folder,
  database: Database,
  grid: Grid3x3,
  'file-spreadsheet': FileSpreadsheet,
  'file-diff': FileDiff,
}

/** Names offered when creating a table. */
export const TABLE_ICON_NAMES = Object.keys(TABLE_ICONS).filter(
  (name) => name !== 'file-spreadsheet' && name !== 'file-diff'
)

export function tableIcon(name: string): LucideIcon {
  return TABLE_ICONS[name] ?? Table
}
