import { useEffect, useState, type ReactNode } from 'react'
import { RefreshCw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { moment } from '@/lib/format'
import { t, tx } from '@/lib/i18n'
import type { Cluster } from '@/lib/store'
import { pick } from '@/lib/utils'

/** How the last one went, by the state the machine wrote. */
const LAST: Record<string, string> = {
  updated: tx('The last update went well: {from} → {to}.'),
  failed: tx('The update to {to} did not go through. The version before is in place.'),
  busy: tx('The update to {to} did not start: the team was at work.'),
  held: tx('Version {to} is set aside: it is installed only if you ask.'),
  // the machine's own detail says the same
  interrupted: tx('An update was cut half way. On the master: sudo fleet-update --rollback --yes'),
}

/** The version in place, the one that is out, and the buttons. The machine itself looks, checks and installs: nothing is chosen here. */
export function UpdatePanel({ cluster }: { cluster: Cluster }) {
  const state = cluster.update
  const [error, setError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  // the page comes with the version: once another one is in place, it is read again
  const outdated = !!state && !!cluster.releases && cluster.releases.version !== state.version
  useEffect(() => {
    if (outdated) location.reload()
  }, [outdated])

  const ask = async (path: string) => {
    setSending(true)
    setError(null)
    try {
      await cluster.change(path, {})
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setSending(false)
    }
  }

  if (!state) return null
  if (state.mode === 'off')
    return (
      <Panel>
        <p className="text-muted-foreground">{t('Updates from here are off. Turn them on once, on the master: sudo fleet-auto auto (at night, by itself) or sudo fleet-auto button (you press).')}</p>
      </Panel>
    )
  const busy = state.asked || state.last?.state === 'running'
  const last = state.last && pick(LAST, state.last.state)
  return (
    <Panel>
      {busy ? (
        <p role="status" className="font-medium">{t('Update under way. The master stops answering for a few minutes, then this page comes back by itself.')}</p>
      ) : (
        <>
          <p className="font-medium">{state.available ? t('Version {version} is out; the master runs {now}.', { version: state.available, now: state.version }) : t('Version {version}, the latest one.', { version: state.version })}</p>
          {state.planned_at && (
            <p>
              {t('Version {version} installs itself from {time}, once nothing runs. If you did not publish it, stop it.', { version: state.planned ?? state.available ?? '', time: moment(state.planned_at) })}
            </p>
          )}
          <p className="text-muted-foreground" role="status">
            {state.checking ? t('Looking for a new version…') : state.checked_at ? t('Last look: {time}.', { time: moment(state.checked_at) }) : t('No look yet.')}
            {state.check_error && ` ${t('The latest version could not be read.')}`}
          </p>
          {last && state.last && <p className="text-muted-foreground">{state.last.to && t(last, { from: state.last.from, to: state.last.to })} {state.last.state !== 'interrupted' && state.last.detail}</p>}
          <div className="mt-1 flex flex-wrap gap-2">
            {state.available && <Button size="sm" disabled={sending} onClick={() => ask('/api/update')}>{t('Update now')}</Button>}
            {state.planned_at && <Button size="sm" variant="outline" disabled={sending || state.holding} onClick={() => ask('/api/update/hold')}>{t('Do not install it')}</Button>}
            <Button size="sm" variant="ghost" disabled={sending || !state.can_check} onClick={() => ask('/api/update/check')}><RefreshCw /> {t('Check now')}</Button>
          </div>
        </>
      )}
      {error && <p role="alert" className="text-destructive">{error}</p>}
    </Panel>
  )
}

function Panel({ children }: { children: ReactNode }) {
  return (
    <section aria-label={t('Update')} className="flex max-w-3xl flex-col gap-2 rounded-lg border bg-card p-5">
      <h2 className="eyebrow">{t('Update')}</h2>
      {children}
    </section>
  )
}
