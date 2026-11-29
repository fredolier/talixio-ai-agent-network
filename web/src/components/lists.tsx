import type { ReactNode } from 'react'
import { Input } from '@/components/ui/input'
import { cn } from '@/lib/utils'

/** A name that leads somewhere else: a role, a command, a machine, a pack. */
export function Chip({ to, children, tone = 'plain', title }: { to?: string; children: ReactNode; tone?: 'plain' | 'link' | 'warn'; title?: string }) {
  const className = cn(
    'inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs whitespace-nowrap',
    tone === 'link' && 'border-foreground/25 font-medium',
    tone === 'warn' && 'border-st-wait/50 text-st-wait',
    tone === 'plain' && 'text-muted-foreground',
    to && 'outline-none transition-colors hover:border-foreground/60 hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50',
  )
  return to ? <a href={to} title={title} className={className}>{children}</a> : <span title={title} className={className}>{children}</span>
}

export function Chips({ children, empty }: { children: ReactNode[]; empty?: string }) {
  return children.length ? <span className="flex flex-wrap gap-1.5">{children}</span> : <span className="text-muted-foreground">{empty ?? '—'}</span>
}

/** One choice among a few, with its label above: a filter of a list. */
export function Pick({ label, value, onChange, options }: { label: string; value: string; onChange: (value: string) => void; options: { value: string; label: string }[] }) {
  return (
    <label className="flex flex-col gap-1 text-xs text-muted-foreground">
      {label}
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="h-9 rounded-md border bg-background px-2.5 text-sm text-foreground outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
      >
        {options.map((option) => (
          <option key={option.value} value={option.value}>{option.label}</option>
        ))}
      </select>
    </label>
  )
}

/** The search box and the filters of a list. */
export function Filters({ label, placeholder, value, onChange, children }: { label: string; placeholder: string; value: string; onChange: (value: string) => void; children?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-end gap-3">
      <label className="flex min-w-[220px] flex-1 flex-col gap-1 text-xs text-muted-foreground">
        {label}
        <Input type="search" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} className="text-foreground" />
      </label>
      {children}
    </div>
  )
}

/** A list on the left, what is selected on the right; one under the other on a narrow screen. */
export function ListDetail({ list, detail }: { list: ReactNode; detail: ReactNode }) {
  return (
    <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,1fr)_minmax(320px,400px)]">
      <div className="min-w-0">{list}</div>
      <aside className="rounded-lg border bg-card p-5 xl:sticky xl:top-6" aria-live="polite">{detail}</aside>
    </div>
  )
}

/** A table whose rows can be chosen. Scrolls sideways rather than squeezing its columns. */
export function Rows({ heads, children }: { heads: string[]; children: ReactNode }) {
  return (
    <div className="overflow-x-auto rounded-lg border bg-card">
      <table className="w-full min-w-[640px] border-collapse text-[13px]">
        <thead>
          <tr>
            {heads.map((head) => (
              <th key={head} scope="col" className="border-b px-4 py-2.5 text-left text-xs font-medium text-muted-foreground">{head}</th>
            ))}
          </tr>
        </thead>
        <tbody>{children}</tbody>
      </table>
    </div>
  )
}

export function Row({ selected, onSelect, children }: { selected: boolean; onSelect: () => void; children: ReactNode }) {
  return (
    <tr
      onClick={onSelect}
      aria-selected={selected}
      className={cn('cursor-pointer border-b align-top transition-colors last:border-b-0 hover:bg-accent/40 [&>td]:px-4 [&>td]:py-2.5', selected && 'bg-accent/70 shadow-[inset_3px_0_0_var(--signal)]')}
    >
      {children}
    </tr>
  )
}

/** The name of a row: a real button, so the list is usable from the keyboard. */
export function RowName({ onSelect, children, mono }: { onSelect: () => void; children: ReactNode; mono?: boolean }) {
  return (
    <button type="button" onClick={onSelect} className={cn('rounded text-left font-semibold outline-none focus-visible:ring-3 focus-visible:ring-ring/50', mono && 'font-mono text-[12.5px]')}>
      {children}
    </button>
  )
}

/** A short explanation at the top of a page: what the thing is, in two sentences. */
export function Explain({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="rounded-lg border bg-card px-5 py-4">
      <h2 className="text-sm font-semibold">{title}</h2>
      <p className="mt-1 max-w-3xl text-[13px] text-muted-foreground">{children}</p>
    </section>
  )
}
