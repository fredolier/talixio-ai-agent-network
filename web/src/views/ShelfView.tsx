import { Empty, Field, PageHeader, Rich } from '@/components/bits'
import { Explain, ListDetail, Row, RowName, Rows } from '@/components/lists'
import { moment } from '@/lib/format'
import { t, tn, tx } from '@/lib/i18n'
import { setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'
import type { ShelfEntry } from '@/lib/types'
import { cn } from '@/lib/utils'

/** The path of a proposal, from the agent that wrote it to the operator who installs it. */
const STEPS = [
  [tx('An agent builds a pack'), tx('In its own work folder, while doing its task.')],
  [tx('It is handed over'), tx('The catalogue agent, on the machine of the master, fetches the folder and files it as a proposal.')],
  [tx('It is reviewed'), tx('The catalogue agent checks its shape and reads it, then writes a verdict: accepted or refused.')],
  [tx('You read the review'), tx('Here. The review was written by an agent: it is an opinion, not an approval.')],
  [tx('You install it, or not'), tx('By hand, on the machine of the master. Until then nothing of it is in service.')],
] as const

const STATE: Record<ShelfEntry['status'], { label: string; className: string }> = {
  submitted: { label: tx('waiting for review'), className: 'border-st-wait/50 text-st-wait' },
  accepted: { label: tx('accepted by the review'), className: 'border-st-working/50 text-st-working' },
  refused: { label: tx('refused by the review'), className: 'border-st-off/50 text-st-off' },
  unreadable: { label: tx('unreadable'), className: 'text-muted-foreground' },
}

function State({ status }: { status: ShelfEntry['status'] }) {
  const state = STATE[status] ?? STATE.unreadable
  return <span className={cn('inline-flex rounded-full border px-2.5 py-0.5 text-xs whitespace-nowrap', state.className)}>{t(state.label)}</span>
}

export function ShelfView({ cluster }: { cluster: Cluster }) {
  const shelf = cluster.catalogue?.shelf
  const entries = shelf?.entries ?? []
  const chosen = useParam('proposal')
  const key = (entry: ShelfEntry) => `${entry.name}/${entry.short}`
  const selected = entries.find((e) => key(e) === chosen) ?? entries[0]
  const select = (entry: ShelfEntry) => setParam('proposal', key(entry))

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Catalogue · Proposals')}
        title={t('Packs proposed by agents')}
        lead={shelf?.configured ? tn(entries.length, '{n} proposal on the shelf.', '{n} proposals on the shelf.') : undefined}
      />
      <Explain title={t('What a proposal is')}>
        {t('An agent may write a pack of its own: a command it lacked, a role worth keeping. It cannot install it. The pack is laid on a shelf, a folder on the machine of the master, where another agent reviews it. Nothing on the shelf is in service: a proposal becomes a pack only when you install it yourself.')}
      </Explain>
      <ol className="grid gap-3 md:grid-cols-5">
        {STEPS.map(([title, body], index) => (
          <li key={title} className="rounded-lg border bg-card px-4 py-3">
            <span className="num text-xs text-muted-foreground">{String(index + 1).padStart(2, '0')}</span>
            <p className="mt-1 font-medium">{t(title)}</p>
            <p className="mt-0.5 text-[13px] text-muted-foreground">{t(body)}</p>
          </li>
        ))}
      </ol>

      {!shelf?.configured ? (
        <Empty title={t('No shelf is set up')}>
          <Rich text={t('Name the folder of the shelf with `shelf_dir` in the configuration file of the master, then restart it. The master only reads this folder.')} />
        </Empty>
      ) : shelf.error ? (
        <Empty title={t('The shelf cannot be read')}>{shelf.error}</Empty>
      ) : !selected ? (
        <Empty title={t('Nothing proposed yet')}>
          <Rich text={t('The shelf is `{dir}`. A proposal appears here once the catalogue agent has filed it.', { dir: shelf.dir ?? '' })} />
        </Empty>
      ) : (
        <ListDetail
          list={
            <div className="flex flex-col gap-2">
            {shelf.truncated && <p role="status" className="rounded-md border border-st-wait/50 bg-st-wait/10 px-3 py-2 text-[13px]">{t('The shelf holds more than is shown here: some proposals are left out. Look at the folder itself.')}</p>}
            <Rows heads={[t('Proposal'), t('Version'), t('State'), t('Filed'), t('Fingerprint')]}>
              {entries.map((entry) => (
                <Row key={key(entry)} selected={entry === selected} onSelect={() => select(entry)}>
                  <td><RowName mono onSelect={() => select(entry)}>{entry.name}</RowName></td>
                  <td className="num">{entry.version || '—'}</td>
                  <td><State status={entry.status} /></td>
                  <td className="num text-muted-foreground">{entry.when ? moment(entry.when * 1000) : '—'}</td>
                  <td className="font-mono text-[12.5px] text-muted-foreground">{entry.short}</td>
                </Row>
              ))}
            </Rows>
            </div>
          }
          detail={<ProposalDetail entry={selected} installed={(cluster.catalogue?.packs ?? []).find((p) => p.name === selected.name)?.id} />}
        />
      )}
    </div>
  )
}

function ProposalDetail({ entry, installed }: { entry: ShelfEntry; installed?: string }) {
  const inService = installed !== undefined && entry.id !== '' && installed === entry.id
  return (
    <div className="flex flex-col gap-5">
      <div>
        <p className="eyebrow">{t('Proposal')}</p>
        <h2 className="mt-1 font-mono text-base font-semibold">{entry.name}</h2>
        <p className="mt-2"><State status={entry.status} /></p>
        <p className="mt-2 text-[13px] text-muted-foreground">{t('All of this is what the shelf says. Any agent allowed to write there can say it; the master checked none of it.')}</p>
      </div>
      <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-2.5">
        <Field label={t('Version')}>{entry.version || '—'}</Field>
        <Field label={t('Fingerprint')} mono>{entry.short}</Field>
        <Field label={t('In service')}>
          {t('No: nothing on the shelf is in service.')}
          {inService && <span className="mt-1 block text-[13px] text-muted-foreground">{t('Its status names the fingerprint of the installed pack. The master did not compare the files.')}</span>}
        </Field>
        <Field label={t('Ready to install')}>{entry.laid_out ? t('A folder of this name is among the accepted packs.') : t('No.')}</Field>
      </dl>
      <div className="border-t pt-4">
        <p className="eyebrow">{t('Review, written by an agent')}</p>
        {entry.review ? (
          <pre className="mt-2 max-h-[420px] overflow-auto rounded-md bg-muted/50 p-3 font-mono text-[12.5px] whitespace-pre-wrap [overflow-wrap:anywhere]">{entry.review}</pre>
        ) : (
          <p className="mt-2 text-muted-foreground">{t('No review yet.')}</p>
        )}
        <p className="mt-3 text-[13px] text-muted-foreground">{t('Shown as plain text. Read the pack itself before installing it: an agent wrote both the pack and its review.')}</p>
      </div>
    </div>
  )
}
