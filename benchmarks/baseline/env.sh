#!/usr/bin/env bash
# Host and toolchain record, printed as TSV key/value. Every result file cites it.
set -euo pipefail
printf 'key\tvalue\n'
printf 'revision\t%s\n' "$(git -C "$(dirname "$0")" rev-parse HEAD)"
printf 'dirty_files\t%s\n' "$(git -C "$(dirname "$0")" status --porcelain | wc -l | tr -d ' ')"
printf 'kernel\t%s\n' "$(uname -srm)"
printf 'hostname\t%s\n' "$(hostname)"
if [[ $(uname) == Linux ]]; then
  cpu=/sys/devices/system/cpu
  distinct() { cat "$@" | sort -uV | paste -sd' ' -; }
  printf 'os\t%s\n' "$(. /etc/os-release && echo "$PRETTY_NAME")"
  printf 'cpu\t%s\n' "$(sed -n 's/^model name[[:space:]]*: //p' /proc/cpuinfo | head -1)"
  printf 'logical_cpus\t%s\n' "$(nproc --all)"
  printf 'smt_siblings\t%s\n' "$(distinct $cpu/cpu[0-9]*/topology/thread_siblings_list)"
  printf 'l3_domains\t%s\n' "$(distinct $cpu/cpu[0-9]*/cache/index3/shared_cpu_list)"
  printf 'memory_bytes\t%s\n' "$(awk '/^MemTotal/ { printf "%d", $2 * 1024 }' /proc/meminfo)"
  printf 'scaling_driver\t%s\n' "$(distinct $cpu/cpu[0-9]*/cpufreq/scaling_driver)"
  printf 'governor\t%s\n' "$(distinct $cpu/cpu[0-9]*/cpufreq/scaling_governor)"
  printf 'energy_preference\t%s\n' "$(distinct $cpu/cpu[0-9]*/cpufreq/energy_performance_preference)"
  printf 'power_profile\t%s\n' "$(powerprofilesctl get 2>/dev/null || echo n/a)"
  printf 'boost\t%s\n' "$(cat $cpu/cpufreq/boost 2>/dev/null || echo n/a)"
  printf 'perf_event_paranoid\t%s\n' "$(cat /proc/sys/kernel/perf_event_paranoid)"
else
  printf 'os\t%s %s\n' "$(sw_vers -productName)" "$(sw_vers -productVersion)"
  printf 'computer_name\t%s\n' "$(scutil --get ComputerName 2>/dev/null || echo n/a)"
  printf 'hw_model\t%s\n' "$(sysctl -n hw.model)"
  printf 'cpu\t%s\n' "$(sysctl -n machdep.cpu.brand_string 2>/dev/null || sysctl -n hw.model)"
  printf 'logical_cpus\t%s\n' "$(sysctl -n hw.logicalcpu)"
  printf 'performance_cores\t%s\n' "$(sysctl -n hw.perflevel0.logicalcpu 2>/dev/null || echo n/a)"
  printf 'memory_bytes\t%s\n' "$(sysctl -n hw.memsize)"
fi
printf 'rustc_stable\t%s\n' "$(rustc +stable --version)"
printf 'rustc_nightly\t%s\n' "$(rustc +nightly --version)"
printf 'cargo_stable\t%s\n' "$(cargo +stable --version)"
