import { useSearchParams } from 'react-router-dom'

function useUrlParam(name: string): [string | null, (value: string | null) => void] {
  const [searchParams, setSearchParams] = useSearchParams()
  const value = searchParams.get(name)
  const setValue = (next: string | null) =>
    setSearchParams((prev) => {
      const p = new URLSearchParams(prev)
      if (next) p.set(name, next)
      else p.delete(name)
      return p
    })
  return [value, setValue]
}

/** The dashboard design draft named in the page URL (`?draft=`), and a setter. */
export function useDraftParam(): [string | null, (draft: string | null) => void] {
  return useUrlParam('draft')
}

/** The table design draft named in the page URL (`?design=`), and a setter. */
export function useDesignParam(): [string | null, (draft: string | null) => void] {
  return useUrlParam('design')
}
