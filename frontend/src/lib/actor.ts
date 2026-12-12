/**
 * Who the app acts as. With Entra sign-in that is the signed-in person; in demo mode
 * it is the user chosen in the "acting as" picker (stored in localStorage).
 */

import { useSyncExternalStore } from 'react'
import { useQuery } from '@tanstack/react-query'
import { getMe } from '@/api/client'
import type { User } from '@/api/types'

const STORAGE_KEY = 'plm.actingAs'

/** Sam Lee, Design Engineer: the backend also uses Sam when no header is sent. */
export const DEFAULT_ACTOR_ID = '00000000-0000-7000-8000-000000000001'

export function getActorId(): string {
  try {
    return localStorage.getItem(STORAGE_KEY) || DEFAULT_ACTOR_ID
  } catch {
    return DEFAULT_ACTOR_ID
  }
}

let memoryActorId: string | null = null
const listeners = new Set<() => void>()

export function setActorId(id: string): void {
  memoryActorId = id
  try {
    localStorage.setItem(STORAGE_KEY, id)
  } catch {
    // Private mode or storage disabled: the choice lasts for this page only.
  }
  listeners.forEach((l) => l())
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** The acting user's id, re-rendering when the header picker changes it. */
export function useActorId(): string {
  return useSyncExternalStore(subscribe, () => memoryActorId ?? getActorId())
}

/** The signed-in or acting user (undefined until it loads). */
export function useCurrentUser(): User | undefined {
  const actorId = useActorId()
  const { data } = useQuery({ queryKey: ['me', actorId], queryFn: getMe })
  return data
}
