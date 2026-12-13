import { useSearchParams } from 'react-router-dom'

/** The design draft named in the page URL (`?draft=`), and a setter. */
export function useDraftParam(): [string | null, (draft: string | null) => void] {
  const [searchParams, setSearchParams] = useSearchParams()
  const draft = searchParams.get('draft')
  const setDraft = (next: string | null) =>
    setSearchParams((prev) => {
      const p = new URLSearchParams(prev)
      if (next) p.set('draft', next)
      else p.delete('draft')
      return p
    })
  return [draft, setDraft]
}
