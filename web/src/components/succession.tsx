import { useState } from 'react'
import { money } from '@/components/catalog'
import { Button } from '@/components/ui/button'
import { day } from '@/lib/format'
import { t } from '@/lib/i18n'
import type { Cluster } from '@/lib/store'
import type { SuccessionItem } from '@/lib/types'

const onDay = (date: string) => day(`${date}T00:00:00`)

/** What happens to one model, in one or two sentences. */
function sentence(item: SuccessionItem) {
  const { decided } = item
  const end = item.ends ? t('It stops on {date}.', { date: onDay(item.ends) }) : t('It is being retired.')
  if (decided?.to) {
    const to = decided.to
    if (decided.by === 'auto') return t('Replaced by {to}, equivalent.', { to })
    if (decided.by === 'stopped') return t('It stopped before anyone had chosen: {to} is used.', { to })
    return t('Replaced by {to}, your choice.', { to })
  }
  if (decided) return `${end} ${t('You kept it.')}`
  if (item.auto && item.from && item.suggested) return `${end} ${t('It will be replaced by {to} on {date}.', { to: item.suggested, date: onDay(item.from) })}`
  return `${end} ${item.choices.length ? t('Choose what replaces it.') : t('Nothing at this provider can replace it: enable another model below.')}`
}

/** The models in use that stop, and what replaces them. Shows nothing when there is none. */
export function Succession({ cluster }: { cluster: Cluster }) {
  const data = cluster.models?.succession
  if (!data || (!data.items.length && !data.error)) return null
  return (
    <section aria-label={t('Models that stop')} className="rounded-lg border bg-card">
      <h2 className="border-b px-4 py-3 text-sm font-semibold">{t('Models that stop')}</h2>
      {data.items.map((item) => <Row key={`${item.provider}/${item.model}/${item.decided?.to ?? ''}`} item={item} cluster={cluster} />)}
      {data.error && (
        <p className="px-4 py-3 text-[13px] text-muted-foreground">{t('The model inventory could not be read last time ({error}): its last answer stays in use.', { error: data.error })}</p>
      )}
    </section>
  )
}

function Row({ item, cluster }: { item: SuccessionItem; cluster: Cluster }) {
  const [to, setTo] = useState(item.decided?.to ?? item.suggested ?? item.choices[0]?.model ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const send = async (choice: string | null) => {
    setBusy(true)
    setError(null)
    try {
      await cluster.change('/api/models/replace', { provider: item.provider, model: item.model, to: choice })
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : t('The request did not complete.'))
    } finally {
      setBusy(false)
    }
  }
  const kept = item.decided !== null && item.decided.to === null
  return (
    <div className="flex flex-wrap items-center gap-x-6 gap-y-2 border-b px-4 py-3 last:border-b-0">
      <div className="min-w-0 flex-[1_1_18rem] text-sm">
        <span className="num font-medium break-all">{item.model}</span> <span className="text-muted-foreground">({item.aliases.join(', ')})</span>
        <span className="block text-[13px] text-muted-foreground">{sentence(item)}</span>
        {error && <span role="alert" className="block text-[13px] text-destructive">{error}</span>}
      </div>
      <div className="flex max-w-full flex-wrap items-center gap-2">
        {item.choices.length > 0 && (
          <>
            <select value={to} onChange={(e) => setTo(e.target.value)} aria-label={t('Replace {model} by', { model: item.model })} className="h-8 max-w-full min-w-0 rounded-md border bg-transparent px-2 text-[13px]">
              {item.choices.map(({ model, price }) => (
                <option key={model} value={model}>{price ? `${model} (${money(price.input)} / ${money(price.output)})` : model}</option>
              ))}
            </select>
            <Button size="sm" disabled={busy || item.decided?.to === to} onClick={() => send(to)}>{t('Use this one')}</Button>
          </>
        )}
        {!kept && <Button size="sm" variant="outline" disabled={busy} onClick={() => send(null)}>{item.decided ? t('Go back to the old one') : t('Keep it')}</Button>}
      </div>
    </div>
  )
}
