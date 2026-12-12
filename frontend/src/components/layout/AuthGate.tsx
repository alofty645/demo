import { ReactNode, useEffect, useState } from 'react'
import { getMe, ApiRequestError } from '@/api/client'
import { Button } from '@/components/ui/button'
import { authMode, initAuth, signOut } from '@/lib/auth'

type GateState =
  | { kind: 'loading' }
  | { kind: 'redirecting' }
  | { kind: 'ready' }
  | { kind: 'no-role'; message: string }
  | { kind: 'error'; message: string }

/**
 * Holds the app back until sign-in is settled. In demo mode that is one request for
 * the sign-in settings; with Entra it also completes or starts Microsoft sign-in and
 * checks the person has a PLM role.
 */
export function AuthGate({ children }: { children: ReactNode }) {
  const [state, setState] = useState<GateState>({ kind: 'loading' })

  useEffect(() => {
    let cancelled = false
    const settle = (next: GateState) => {
      if (!cancelled) setState(next)
    }
    ;(async () => {
      try {
        if ((await initAuth()) === 'redirecting') {
          settle({ kind: 'redirecting' })
          return
        }
        if (authMode() === 'entra') {
          await getMe()
        }
        settle({ kind: 'ready' })
      } catch (error) {
        if (error instanceof ApiRequestError && error.status === 403) {
          settle({ kind: 'no-role', message: error.message })
        } else if (error instanceof ApiRequestError && error.status === 401) {
          settle({ kind: 'redirecting' })
        } else {
          settle({ kind: 'error', message: error instanceof Error ? error.message : String(error) })
        }
      }
    })()
    return () => {
      cancelled = true
    }
  }, [])

  if (state.kind === 'ready') return <>{children}</>

  return (
    <div className="h-screen flex items-center justify-center p-6">
      <div className="max-w-md text-center space-y-3">
        {state.kind === 'loading' && <p className="text-muted-foreground">Loading…</p>}
        {state.kind === 'redirecting' && (
          <p className="text-muted-foreground">Taking you to Microsoft sign-in…</p>
        )}
        {state.kind === 'no-role' && (
          <>
            <h1 className="text-lg font-semibold">You are signed in, but not set up for PLM</h1>
            <p className="text-sm text-muted-foreground">{state.message}</p>
            <Button variant="outline" onClick={() => void signOut()}>
              Sign out
            </Button>
          </>
        )}
        {state.kind === 'error' && (
          <>
            <h1 className="text-lg font-semibold">Sign-in did not complete</h1>
            <p className="text-sm text-muted-foreground">{state.message}</p>
            <Button onClick={() => window.location.assign('/')}>Try again</Button>
          </>
        )}
      </div>
    </div>
  )
}
