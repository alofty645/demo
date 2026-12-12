import { LogOut, UserRound } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useCurrentUser } from '@/lib/actor'
import { signOut } from '@/lib/auth'

/** Header badge for the person signed in with Microsoft Entra ID, with sign-out. */
export function SignedInUser() {
  const user = useCurrentUser()
  return (
    <div className="flex items-center gap-2">
      <UserRound className="h-4 w-4 text-muted-foreground" />
      <div className="flex flex-col items-end leading-tight">
        <span className="text-sm">{user?.name ?? 'Signed in'}</span>
        {user && <span className="text-[11px] text-muted-foreground">{user.role}</span>}
      </div>
      <Button
        variant="ghost"
        size="sm"
        className="h-8"
        onClick={() => void signOut()}
        aria-label="Sign out"
      >
        <LogOut className="h-4 w-4 mr-1" />
        Sign out
      </Button>
    </div>
  )
}
