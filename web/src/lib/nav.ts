// Where the page is: `#view?key=value`. Lists link to each other this way (a role to its
// commands, a command to its roles, an agent to its machine), and the address can be kept.

import { useSyncExternalStore } from 'react'

const subscribe = (listener: () => void) => {
  window.addEventListener('hashchange', listener)
  return () => window.removeEventListener('hashchange', listener)
}

/** The address of a view, with what it should show first. */
export const href = (view: string, params?: Record<string, string | undefined>) => {
  const query = new URLSearchParams()
  for (const [key, value] of Object.entries(params ?? {})) if (value) query.set(key, value)
  const text = query.toString()
  return `#${view}${text ? `?${text}` : ''}`
}

/** One parameter of the current address; the component is rendered again when it changes. */
export function useParam(key: string): string {
  const hash = useSyncExternalStore(subscribe, () => location.hash)
  return new URLSearchParams(hash.split('?')[1] ?? '').get(key) ?? ''
}

/** Changes one parameter without leaving the view, and without a new entry in the history. */
export function setParam(key: string, value: string) {
  const [view, rest = ''] = location.hash.slice(1).split('?')
  const query = new URLSearchParams(rest)
  if (value) query.set(key, value)
  else query.delete(key)
  const text = query.toString()
  history.replaceState(null, '', `#${view}${text ? `?${text}` : ''}`)
  window.dispatchEvent(new HashChangeEvent('hashchange'))
}
