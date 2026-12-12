/** Wording for approval flows: who decides a step. */

import type { Person, StepRule } from '@/api/types'

/** "Priya Shah", "Alex Chen or Priya Shah", "Alex Chen and Priya Shah". */
export function joinNames(people: Person[] | string[], word: 'or' | 'and'): string {
  const names = people.map((p) => (typeof p === 'string' ? p : p.name))
  if (names.length === 0) return 'nobody'
  if (names.length === 1) return names[0]
  return `${names.slice(0, -1).join(', ')} ${word} ${names[names.length - 1]}`
}

/** Who decides a step, in words. */
export function approversText(step: {
  rule: StepRule
  anyone_with_role?: boolean
  approvers: Person[]
}): string {
  if (step.anyone_with_role) return `Any approver (${joinNames(step.approvers, 'or')})`
  if (step.rule === 'all') return `All of ${joinNames(step.approvers, 'and')}`
  return step.approvers.length > 1
    ? `Any of ${joinNames(step.approvers, 'or')}`
    : joinNames(step.approvers, 'or')
}
