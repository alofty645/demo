/**
 * Sign-in. The API says which mode it runs in (`GET /api/auth/config`):
 *
 * - `demo`: no sign-in; the header picker chooses who you act as (lib/actor.ts).
 * - `entra`: Microsoft Entra ID. Authorization code flow with PKCE via oidc-client-ts;
 *   tokens live in sessionStorage (gone when the tab closes) and are renewed with the
 *   refresh token. Every API call sends the access token as `Authorization: Bearer`.
 *
 * IT's setup steps are in docs/entra-id-setup.md.
 */

import { UserManager, WebStorageStateStore } from 'oidc-client-ts'

export type AuthConfig =
  | { mode: 'demo' }
  | {
      mode: 'entra'
      authority: string
      client_id: string
      tenant_id: string
      scopes: string[]
    }

/** Path Microsoft sends people back to after sign-in. IT registers `<app URL>/auth/callback`. */
export const CALLBACK_PATH = '/auth/callback'

let config: AuthConfig = { mode: 'demo' }
let manager: UserManager | null = null

export function authMode(): AuthConfig['mode'] {
  return config.mode
}

/** Only same-site paths, so a crafted sign-in state can't send people elsewhere. */
function safeReturnPath(value: unknown): string {
  return typeof value === 'string' && value.startsWith('/') && !value.startsWith('//') ? value : '/'
}

let initPromise: Promise<'ready' | 'redirecting'> | null = null

/**
 * Loads the sign-in mode and, with Entra, makes sure someone is signed in.
 * Returns `redirecting` when the browser is on its way to Microsoft. Runs once per
 * page load (a sign-in code can only be redeemed once, and React may mount twice).
 */
export function initAuth(): Promise<'ready' | 'redirecting'> {
  initPromise ??= startAuth()
  return initPromise
}

async function startAuth(): Promise<'ready' | 'redirecting'> {
  const response = await fetch('/api/auth/config')
  if (!response.ok) {
    throw new Error(`Could not load sign-in settings (${response.status})`)
  }
  config = (await response.json()) as AuthConfig
  if (config.mode !== 'entra') {
    return 'ready'
  }

  const origin = window.location.origin
  manager = new UserManager({
    authority: config.authority,
    client_id: config.client_id,
    redirect_uri: origin + CALLBACK_PATH,
    post_logout_redirect_uri: origin + '/',
    response_type: 'code',
    scope: ['openid', 'profile', 'offline_access', ...config.scopes].join(' '),
    userStore: new WebStorageStateStore({ store: window.sessionStorage }),
    automaticSilentRenew: true,
    loadUserInfo: false,
  })

  if (window.location.pathname === CALLBACK_PATH) {
    const user = await manager.signinRedirectCallback()
    const state = user.state as { returnTo?: unknown } | undefined
    window.history.replaceState(null, '', safeReturnPath(state?.returnTo))
    return 'ready'
  }

  const user = await manager.getUser()
  if (user && !user.expired) {
    return 'ready'
  }
  if (user?.refresh_token) {
    try {
      await manager.signinSilent()
      return 'ready'
    } catch {
      // Refresh token expired or revoked: sign in again below.
    }
  }
  await signIn()
  return 'redirecting'
}

/** Sends the browser to Microsoft sign-in, coming back to the current page. */
export async function signIn(): Promise<void> {
  if (!manager) return
  await manager.signinRedirect({
    state: { returnTo: window.location.pathname + window.location.search },
  })
}

export async function signOut(): Promise<void> {
  if (!manager) return
  const user = await manager.getUser()
  await manager.removeUser()
  await manager.signoutRedirect({ id_token_hint: user?.id_token })
}

/** The access token for API calls, renewed first if it is about to expire. Null in demo mode. */
export async function accessToken(): Promise<string | null> {
  if (!manager) return null
  let user = await manager.getUser()
  if (user && (user.expires_in ?? 0) < 60) {
    try {
      user = await manager.signinSilent()
    } catch {
      user = null
    }
  }
  return user?.access_token ?? null
}
