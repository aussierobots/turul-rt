#!/usr/bin/env bash
# Host and toolchain record, printed as TSV key/value. Every result file cites it.
set -euo pipefail
printf 'key\tvalue\n'
printf 'revision\t%s\n' "$(git -C "$(dirname "$0")" rev-parse HEAD)"
printf 'dirty_files\t%s\n' "$(git -C "$(dirname "$0")" status --porcelain | wc -l | tr -d ' ')"
printf 'os\t%s %s\n' "$(sw_vers -productName)" "$(sw_vers -productVersion)"
printf 'kernel\t%s\n' "$(uname -srm)"
printf 'hostname\t%s\n' "$(hostname)"
printf 'computer_name\t%s\n' "$(scutil --get ComputerName 2>/dev/null || echo n/a)"
printf 'hw_model\t%s\n' "$(sysctl -n hw.model)"
printf 'cpu\t%s\n' "$(sysctl -n machdep.cpu.brand_string 2>/dev/null || sysctl -n hw.model)"
printf 'logical_cpus\t%s\n' "$(sysctl -n hw.logicalcpu)"
printf 'performance_cores\t%s\n' "$(sysctl -n hw.perflevel0.logicalcpu 2>/dev/null || echo n/a)"
printf 'memory_bytes\t%s\n' "$(sysctl -n hw.memsize)"
printf 'rustc_stable\t%s\n' "$(rustc +stable --version)"
printf 'rustc_nightly\t%s\n' "$(rustc +nightly --version)"
printf 'cargo_stable\t%s\n' "$(cargo +stable --version)"
