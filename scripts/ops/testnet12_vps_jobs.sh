# Source in the dedicated T12 VPS build shell. Call select_build_jobs
# after cold.stopped and before each Cargo invocation. Keep the live
# memory, swap and disk monitor running for the entire build.
# Headroom for OS and restore is identical to meter.py. Use up to all
# effective cores, budgeting 1280 MiB per concurrent debug build job.
build_job_limit() {
 local cpus=$1 free_kib=$2 jobs
 (( cpus >= 1 && free_kib >= 8388608 )) || return 1
 jobs=$(( (free_kib - 8388608) / 1310720 ))
 if (( jobs < 1 ));then jobs=1;fi
 if (( jobs > cpus ));then jobs=$cpus;fi
 printf '%s\n' "$jobs"
}
select_build_jobs() {
 local cpus free_kib
 cpus=$(nproc)
 free_kib=$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo)
 CARGO_BUILD_JOBS=$(build_job_limit "$cpus" "$free_kib") || return 1
 export CARGO_BUILD_JOBS
 echo "phase=$1 nproc=$cpus availableKiB=$free_kib CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS"
}
