import { Fragment } from 'react'
import type { NoteConfig, NoteData } from '@/api/types'
import { RAG_STYLES, describeRule, splitText } from '@/lib/notes'
import { cn } from '@/lib/utils'

/** A commentary block: the person's text with live values filled in, and its RAG flag. */
export function NoteBody({ config, data }: { config: NoteConfig; data: NoteData }) {
  const rag = data.rag
  const rule = rag && rag.rule !== null ? config.rag_rules?.[rag.rule] : undefined
  return (
    <div className="space-y-3">
      {rag && (
        <div className="flex items-center gap-2 text-xs">
          <span
            className={cn(
              'inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-medium',
              RAG_STYLES[rag.color].pill
            )}
          >
            <span className={cn('h-2 w-2 rounded-full', RAG_STYLES[rag.color].dot)} />
            {RAG_STYLES[rag.color].label}
          </span>
          <span className="text-muted-foreground">
            {rule ? `because ${describeRule(rule)}` : 'no rule matched'}
          </span>
        </div>
      )}
      <p className="text-sm leading-relaxed whitespace-pre-wrap">
        {splitText(config.text).map((part, i) => {
          if (!part.name) return <Fragment key={i}>{part.text}</Fragment>
          const v = data.values[part.name]
          if (!v || 'problem' in v) {
            return (
              <span
                key={i}
                className="text-warning font-semibold"
                title={v && 'problem' in v ? v.problem : 'No value with this name'}
              >
                ?
              </span>
            )
          }
          return (
            <strong
              key={i}
              className="font-semibold tabular-nums"
              title={`${v.records.toLocaleString()} records`}
            >
              {v.display}
            </strong>
          )
        })}
      </p>
      {data.updated_by && data.updated_at && (
        <p className="text-[11px] text-muted-foreground">
          Text by {data.updated_by}, {new Date(data.updated_at).toLocaleString()} · numbers live
        </p>
      )}
    </div>
  )
}
