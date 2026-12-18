#!/usr/bin/env bash
# Measures what the agent team's Claude Code sessions really weigh on this machine (PRD S-14), to choose where they run
# and how many at once. Run as root on the sessions machine while one or more sessions work (start one from the
# assistant or ask the master), for 20 minutes by default:
#
#   sudo bash fleet-measure.sh            # 20 minutes, a sample every 10 seconds
#   sudo bash fleet-measure.sh 45         # 45 minutes
#
# It writes every sample to /root/fleet-measure-<date>.csv and ends with the peaks, the averages and the
# CODE_MAX_PARALLEL this machine can hold (memory: the heaviest session seen, 2 GB kept for the system; CPU: the
# average use of a session). Reads only: it changes nothing.
set -euo pipefail
minutes="${1:-20}"
[[ "$minutes" =~ ^[0-9]{1,3}$ ]] && [ "$minutes" -ge 1 ] || { echo "usage: $0 [minutes]" >&2; exit 2; }
[ "$(id -u)" = 0 ] || { echo "STOP: run as root" >&2; exit 1; }
command -v docker >/dev/null || { echo "STOP: no docker here: run it on the sessions machine" >&2; exit 1; }
out="/root/fleet-measure-$(date +%Y%m%d-%H%M).csv"
cpus=$(nproc)
mem_total_mb=$(awk '/MemTotal/ { print int($2 / 1024) }' /proc/meminfo)
echo "time,what,cpu_percent,memory_mb" > "$out"
echo "measuring for $minutes minutes on $(hostname): $cpus CPUs, $mem_total_mb MB; samples in $out"

# docker's sizes (12.5MiB, 1.2GiB, 800kB) in MB
to_mb() { awk -v v="$1" 'BEGIN { n = v + 0; u = v; sub(/^[0-9.]+/, "", u);
    f = (u ~ /^G/) ? 1024 : (u ~ /^M/) ? 1 : (u ~ /^[kK]/) ? 1 / 1024 : 1 / 1048576; printf "%.0f", n * f }'; }

end=$(( $(date +%s) + minutes * 60 ))
n=0
while [ "$(date +%s)" -lt "$end" ]; do
    now=$(date +%H:%M:%S)
    load=$(awk '{ print $1 }' /proc/loadavg)
    avail_mb=$(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo)
    echo "$now,machine,$(awk -v l="$load" -v c="$cpus" 'BEGIN { printf "%.0f", 100 * l / c }'),$(( mem_total_mb - avail_mb ))" >> "$out"
    names="$(docker ps --filter label=talixio.code --format '{{.Names}}')"
    if [ -n "$names" ]; then
        # shellcheck disable=SC2086
        docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' $names 2>/dev/null | while read -r name cpu used _; do
            echo "$now,${name#talixio-code-},${cpu%\%},$(to_mb "$used")" >> "$out"
        done || true
    fi
    n=$((n + 1))
    sleep 10
done

python3 - "$out" "$cpus" "$mem_total_mb" "$n" <<'PY'
import csv, sys
from collections import defaultdict
path, cpus, mem_total, samples = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
rows = list(csv.DictReader(open(path)))
by = defaultdict(list)
for r in rows:
    by[r["what"]].append((float(r["cpu_percent"] or 0), int(r["memory_mb"] or 0)))
machine = by.pop("machine", [])
print(f"\n{samples} samples. Machine: load at most {max((c for c, _ in machine), default=0):.0f} % of its {cpus} CPUs, "
      f"memory used at most {max((m for _, m in machine), default=0)} of {mem_total} MB.")
if not by:
    print("No code session ran during the measure: start one (from the assistant, or ask the master) and measure again.")
    sys.exit(0)
peak_mem = max(m for v in by.values() for _, m in v)
avg_cpu = sum(c for v in by.values() for c, _ in v) / sum(len(v) for v in by.values())   # % of one CPU
for name, v in sorted(by.items()):
    print(f"  session {name}: CPU {sum(c for c, _ in v) / len(v):.0f} % on average (peak {max(c for c, _ in v):.0f} %), "
          f"memory peak {max(m for _, m in v)} MB, {len(v)} samples")
by_mem = max(1, (mem_total - 2048) // max(peak_mem, 1))
by_cpu = max(1, int(cpus * 100 // max(avg_cpu, 1)))
fit = min(by_mem, by_cpu, 8)
print(f"\nThis machine holds {fit} session(s) at once (memory allows {by_mem}, CPU {by_cpu}; at most 8).")
print(f"In the master's fleet.env: CODE_MAX_PARALLEL={fit}, then sudo bash fleet-secrets.sh")
PY
