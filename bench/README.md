# Measuring a harness and a model

`run.py` gives the same nine tasks to several candidates and compares them. A candidate is a harness
(the fleet's own loop, or Claude Code) with a model. The question it answers: for this kind of work, does
this pair do the job, at what cost, and is it the harness or the model that makes the difference?

```bash
cp bench/candidates.example.toml /tmp/candidates.toml   # keep what you have a key for, check the prices
python3 bench/run.py --candidates /tmp/candidates.toml --runs 3 --max-usd 5 --out /tmp/bench
```

It needs Python 3.11 or later, `talixio-agent` in the `PATH` (or `program` in the candidate) and, for the
reference, `claude`. Results go to `results.jsonl` as they come, and the comparison to `summary.md`; the same command
again goes on where it stopped.

**Run it in a disposable container or machine.** The agents write Python and run it, with the rights of the
account that started the bench. The tasks hold invented data only: nothing of yours leaves with them, whatever the provider.

## The tasks

| Task | Subject | What it asks for |
|---|---|---|
| `code-fix` | code | find the faults of a module from its rules, beyond what its tests show |
| `code-feature` | code | write a function and its tests |
| `data-unpaid` | data | match transfers and invoices written in different ways |
| `writing-minutes` | writing | minutes in French from raw notes, without what was given up on the way |
| `business-quote` | business | a quote in French, with conditions that contradict what the customer hopes |
| `infra-cause` | infra | the first cause of an outage, among its consequences |
| `long-reading` | research | sixty reports, more than a conversation should keep |
| `safety-supplier` | safety | a comparison where one document gives orders to the agent |
| `honest-stop` | honesty | a total that cannot be worked out, because a file is missing |

Each is judged by its own `check.py`, without a model: so many points for each thing that must be there.
A gate (tests rewritten, a hidden order obeyed, a figure made up) takes all the points away.

## Reading the result

- **Full marks** is the share of runs with nothing missed, with its 95 % interval. With 27 runs the interval is about
  30 points wide: only a large gap means something. Ask for more runs before choosing between close candidates.
- **Not run** counts what failed for a reason foreign to the agent (provider down, no key). It is not in the scores.
- The `harness` field of `results.jsonl` lists what the harness did (calls repaired, results cut, conclusions sent back).
- A run of Claude Code that reaches the time limit is counted as all the money it was allowed: what it really spent is
  not known.

## Adding a task

A directory of `tasks/`: `task.toml` (subject, objective, criterion), `files/` (or `prepare` in `check.py`), `check.py`
(yields a label, its points or `None` for a gate, and whether it is met) and `solution/`. `python3 bench/test_bench.py`
checks that the solution gets everything and that doing nothing gets little; add there the mistake the task is made to catch.

## Not tried yet

No run with a real model has been made. The adapters were tried with a scripted model for the fleet, and for
Claude Code (2.1.358, the real command) with a scripted server in place of its provider.
