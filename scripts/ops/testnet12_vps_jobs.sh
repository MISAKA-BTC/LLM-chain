# Source in the dedicated T12 VPS build shell. Call select_build_jobs
# after cold.stopped and before each Cargo invocation. Keep the live
# memory, swap and disk monitor running for the entire build.
# Headroom for OS and restore is identical to meter.py. Use up to all
# effective cores, budgeting 1280 MiB per concurrent debug build job.
build_job_limit() {
 local cpus=$1 free_kib=$2 jobs phase=${3:-light}
 (( cpus >= 1 && free_kib >= 8388608 )) || return 1
 case "$phase" in
  regression|archive-test|archive-reader)
   # A single busy compiler consumed the last ~10 GiB on seat7.
   # Budget one heavy worker separately. Reassign if even one won't fit.
   (( free_kib >= 19*1048576 )) || return 1
   jobs=$((1 + (free_kib - 19*1048576) / 1310720));;
  light) jobs=$(( (free_kib - 8388608) / 1310720 ));;
  *) return 1;;
 esac
 if (( jobs < 1 ));then jobs=1;fi
 if (( jobs > cpus ));then jobs=$cpus;fi
 printf '%s\n' "$jobs"
}
select_build_jobs() {
 local cpus free_kib
 cpus=$(nproc)
 free_kib=$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo)
 CARGO_BUILD_JOBS=$(build_job_limit "$cpus" "$free_kib" "$1") || {
  echo "phase=$1 nproc=$cpus availableKiB=$free_kib no safe job count on this host" >&2
  return 1
 }
 export CARGO_BUILD_JOBS
 echo "phase=$1 nproc=$cpus availableKiB=$free_kib CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS"
}

# For a repeat of the same release profile after a four-job build.
# Pass the observed drop in MemAvailable (KiB) from that build. Reserve
# 8 GiB for recovery and at least 11 GiB for the largest compiler.
# Increase by at most one job per measurement, with 1536 MiB headroom.
release_retry_jobs() {
 local cpus=$1 free_kib=$2 drop_kib=$3 room jobs estimate
 (( cpus >= 1 && drop_kib > 0 && free_kib >= 19*1048576 )) || return 1
 room=$((free_kib - 8*1048576))
 estimate=$((11*1048576 + 3*524288))
 if (( drop_kib > estimate ));then estimate=$drop_kib;fi
 jobs=4
 if (( room >= estimate + 1572864 ));then
  jobs=5
 elif (( room < estimate ));then
  jobs=$((4 - (estimate - room + 524287) / 524288))
  if (( jobs < 1 ));then jobs=1;fi
 fi
 if (( jobs > cpus ));then jobs=$cpus;fi
 printf '%s\n' "$jobs"
}
