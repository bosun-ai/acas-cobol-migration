#!/bin/sh
# Start an ACAS audit container the way RepoMod starts audit containers (bench/bench/trials/containers.py): fresh
# volumes, the capabilities and kernel mounts Parity's audit needs. The Parity project (proof/, or SUITE) is copied
# to RUN_DIR/proof with the ACAS sources the record layouts are read from (src/) and the driver.
# Usage: container.sh NAME IMAGE RUN_DIR [SUITE]
#   RUN_DIR is mounted at /run-dir. SUITE (a directory with its own Parityfile and specs, such as hidden/) replaces
#   the project's.
# Another ACAS case reuses it with CASE (its directory, default this case's), SOURCES (the ACAS source directories
# the audit reads record layouts from, default "copybooks stock") and DRIVERS (directories whose *.py make up the
# driver, in order, default CASE/driver).
set -eu
name=$1 image=$2 run=$3 suite=${4:-}
here=$(cd "$(dirname "$0")" && pwd)
case_dir=${CASE:-$here/..}
sources=${SOURCES:-copybooks stock}
drivers=${DRIVERS:-$case_dir/driver}
mkdir -p "$run"
chmod 755 "$run"
rm -rf "$run/proof"
cp -R "$case_dir/proof" "$run/proof"
if [ -n "$suite" ]; then
  rm -rf "$run/proof/specs" "$run/proof"/Parityfile*
  cp -R "$suite/." "$run/proof/"
fi
docker rm -f -v "$name" > /dev/null 2>&1 || true
docker run -d --name "$name" --hostname "${ACAS_HOSTNAME:-$name}" --network none \
  --cgroupns private --ulimit memlock=-1:-1 \
  --security-opt apparmor=unconfined --security-opt seccomp=unconfined \
  --tmpfs /tmp:rw,exec,mode=1777 \
  --cap-add SYS_ADMIN --cap-add SYS_PTRACE --cap-add NET_ADMIN --cap-add BPF --cap-add PERFMON \
  -v /usr -v /etc -v /var -v /root -v /opt \
  -v "$(cd "$run" && pwd)":/run-dir \
  "$image" /usr/bin/tini -- sleep infinity > /dev/null
docker exec -u root "$name" sh -c 'set -e; mkdir -p /tmp/repomod-cgroup /sys/kernel/tracing /sys/fs/bpf
  mount -t cgroup2 none /tmp/repomod-cgroup; mount --bind /tmp/repomod-cgroup /sys/fs/cgroup
  mount -t tracefs tracefs /sys/kernel/tracing; mount -t bpf bpffs /sys/fs/bpf'
# The ACAS sources as built (record layouts for the audit) and this checkout's driver, both inside the project so
# Parity's identity covers them.
docker exec -u root "$name" sh -c "mkdir -p /run-dir/proof/src && cd /opt/legacy/src && cp -R $sources /run-dir/proof/src/"
mkdir -p "$run/proof/driver"
for d in $drivers; do cp "$d/"*.py "$run/proof/driver/"; done
