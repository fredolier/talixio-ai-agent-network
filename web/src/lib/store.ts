import { useCallback, useEffect, useRef, useState } from 'react'
import { t } from './i18n'
import { api, forgetToken, keepToken, savedToken, Unauthorized } from './api'
import type { ActivityEvent, Agent, CatalogueData, InstalledRole, ModelsData, Release, RoleEntry, UpdateState } from './types'

const KEPT = 5000
/** The provider being authorized in the browser, for the time of the round trip. */
const OAUTH = 'talixio-oauth'

export interface Cluster {
  token: string
  tree: Agent
  events: ActivityEvent[]
  offline: boolean
  models: ModelsData | null
  roles: RoleEntry[] | null
  installedRoles: InstalledRole[]
  /** Installed packs, destinations and the shelf; `null` until read (or on an older master). */
  catalogue: CatalogueData | null
  releases: { version: string; releases: Release[] } | null
  /** The master's own update; `null` until read. */
  update: UpdateState | null
  refresh: () => void
  /** What came back from an authorization in the browser. */
  notice: string | null
  /** Asks the master for a change (connection, activation…), then reads the models again. */
  change: <T>(path: string, body: unknown) => Promise<T>
  /** Leaves for the provider to authorize the master; the return lands on this page. */
  authorize: (provider: string) => Promise<void>
  send: (text: string) => Promise<void>
  stop: (id: string) => Promise<void>
}

/** The state of the cluster, read again every second and a half while the page is visible. */
export function useCluster() {
  const [token, setToken] = useState<string | null>(savedToken)
  const [loginError, setLoginError] = useState<string | null>(null)
  const [tree, setTree] = useState<Agent | null>(null)
  const [events, setEvents] = useState<ActivityEvent[]>([])
  const [offline, setOffline] = useState(false)
  const [models, setModels] = useState<Cluster['models']>(null)
  const [roles, setRoles] = useState<RoleEntry[] | null>(null)
  const [installedRoles, setInstalledRoles] = useState<InstalledRole[]>([])
  const [catalogue, setCatalogue] = useState<CatalogueData | null>(null)
  const [releases, setReleases] = useState<Cluster['releases']>(null)
  const [update, setUpdate] = useState<UpdateState | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const after = useRef(0)
  const busy = useRef(false)
  const round = useRef(0)

  const logout = useCallback((message?: string) => {
    forgetToken()
    after.current = 0
    setToken(null)
    setTree(null)
    setEvents([])
    setRoles(null)
    setLoginError(message ?? null)
  }, [])

  // a master being updated does not answer: the last state stays on the screen
  const readUpdate = useCallback(async () => {
    if (token) await api<UpdateState>(token, '/api/update').then(setUpdate).catch(() => {})
  }, [token])

  const refresh = useCallback(async () => {
    if (!token || busy.current || document.hidden) return
    busy.current = true
    try {
      const [nextTree, log] = await Promise.all([
        api<Agent>(token, '/api/tree'),
        api<{ events: ActivityEvent[] }>(token, `/api/activity?after=${after.current}&limit=2000`),
      ])
      setOffline(false)
      setTree(nextTree)
      if (log.events.length) {
        after.current = log.events[log.events.length - 1].id
        setEvents((old) => [...old, ...log.events].slice(-KEPT))
      }
      // the role directory and the update change little: one read out of six
      if (round.current++ % 6 === 0) {
        readUpdate()
        api<{ roles: RoleEntry[]; installed?: InstalledRole[] }>(token, '/api/roles')
          .then((r) => {
            setRoles(r.roles)
            setInstalledRoles(r.installed ?? [])
          })
          .catch(() => {})
        api<CatalogueData>(token, '/api/catalogue').then(setCatalogue).catch(() => {})
      }
    } catch (error) {
      if (error instanceof Unauthorized) logout(error.message)
      else setOffline(true)
    } finally {
      busy.current = false
    }
  }, [token, logout, readUpdate])

  useEffect(() => {
    if (!token) return
    round.current = 0
    refresh()
    const reload = () => api<Cluster['models']>(token, '/api/models').then(setModels).catch(() => {})
    // back from an authorization started here: the code goes to the master and leaves the address bar
    const code = new URLSearchParams(location.search).get('code')
    // the mark only holds for ten minutes, like the authorization on the master
    const [pending, since] = (sessionStorage.getItem(OAUTH) ?? '').split(' ')
    const expired = !!pending && Date.now() - Number(since) > 600_000
    if (expired) sessionStorage.removeItem(OAUTH)
    if (code && pending && !expired) {
      sessionStorage.removeItem(OAUTH)
      history.replaceState(null, '', `${location.pathname}#fournisseurs`)
      api(token, `/api/providers/${encodeURIComponent(pending)}/oauth/finish`, { code })
        .then(() => setNotice(t('Provider connected. You can now enable its models.')))
        .catch((error: Error) => setNotice(t('Authorization did not complete: {error}', { error: error.message })))
        .finally(reload)
    } else reload()
    api<Cluster['releases']>(token, '/api/releases').then(setReleases).catch(() => {})
    const timer = setInterval(refresh, 1500)
    const onVisible = () => !document.hidden && refresh()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [token, refresh])

  const login = useCallback(async (candidate: string, remember: boolean) => {
    try {
      await api<Agent>(candidate, '/api/tree')
      keepToken(candidate, remember)
      setLoginError(null)
      setToken(candidate)
    } catch (error) {
      setLoginError(error instanceof Unauthorized ? error.message : t('Master unreachable.'))
    }
  }, [])

  const cluster: Cluster | null =
    token && tree
      ? {
          token,
          tree,
          events,
          offline,
          models,
          roles,
          installedRoles,
          catalogue,
          releases,
          update,
          refresh,
          notice,
          change: async <T,>(path: string, body: unknown) => {
            setNotice(null)
            try {
              return await api<T>(token, path, body)
            } finally {
              api<Cluster['models']>(token, '/api/models').then(setModels).catch(() => {})
              await readUpdate()
              refresh()
            }
          },
          authorize: async (provider) => {
            const { url } = await api<{ url: string }>(token, `/api/providers/${encodeURIComponent(provider)}/oauth`, { callback: `${location.origin}/` })
            sessionStorage.setItem(OAUTH, `${provider} ${Date.now()}`)
            location.assign(url)
          },
          send: async (text) => {
            await api(token, '/api/messages', { text })
            refresh()
          },
          stop: async (id) => {
            await api(token, `/api/agents/${encodeURIComponent(id)}/stop`, {})
            refresh()
          },
        }
      : null

  return { cluster, waiting: !!token && !tree, login, loginError, logout }
}
