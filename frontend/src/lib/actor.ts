/** Demo identity ("acting as"). There is no sign-in in the POC. */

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

export function setActorId(id: string): void {
  try {
    localStorage.setItem(STORAGE_KEY, id)
  } catch {
    // Private mode or storage disabled: the choice lasts for this page only.
  }
}
