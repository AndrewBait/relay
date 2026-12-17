#!/usr/bin/env bash
# Foreground local development server. Ctrl+C stops every process started here.
set -euo pipefail
cd "$(dirname "$0")"
umask 077
name=relay
api=8131
ui=8331
export PGPORT=55531 PGHOST=127.0.0.1 PGUSER=lab PGDATABASE=postgres
unset PGOPTIONS PGSERVICE PGHOSTADDR PGSSLMODE PGPASSFILE
mkdir -p .local
mode=${1:-start}
case "$mode" in
 start) npm ci --ignore-scripts && npm run build || exit 1; cargo build --locked --bin "$name";;
 run|test) ;;
 *) echo "Use ./run.sh [start|run|test]" >&2;exit 2;;
esac
if ! mkdir .local/running 2>/dev/null; then
 echo "Another instance is running. Check .local/running before retrying." >&2;exit 1
fi
db_started=0
pids=()
cleanup(){
 trap - EXIT INT TERM
 for pid in "${pids[@]:-}";do
  if [[ -n "$pid" ]];then kill "$pid" 2>/dev/null || true;fi
 done
 wait || true
 if [[ "$db_started" == 1 ]];then pg_ctl -D .local/pg -m fast -w stop;fi
 rmdir .local/running
}
trap cleanup EXIT
trap 'exit 0' INT TERM
for secret in owner key; do
 if [[ ! -s ".local/$secret" ]];then openssl rand -hex 32 > ".local/$secret";fi
done
export PGPASSWORD="$(cat .local/owner)"
if [[ ! -f .local/pg/PG_VERSION ]]; then
 initdb -D .local/pg -U lab --pwfile=.local/owner --auth=scram-sha-256 --locale=C -E UTF8 >/dev/null
fi
pg_ctl -D .local/pg -l .local/database.log -o "-h 127.0.0.1 -p $PGPORT -k ''" -w start
db_started=1
db="$name"
if [[ "$mode" == test ]];then db="${name}_test";fi
if [[ "$(psql -XAtc "select 1 from pg_database where datname='$db'")" != 1 ]];then createdb "$db";fi
export DATABASE_URL="postgres://lab:$PGPASSWORD@127.0.0.1:$PGPORT/$db"
unset PGPASSWORD
if [[ "$mode" == test ]];then
 TEST_DATABASE_URL="$DATABASE_URL" cargo test --locked
 exit
fi
export API_KEY="$(cat .local/key)"
openssl rand -hex 32 > .local/session
unset RELAY_SECONDARY_KEY
export RECEIVER_PORT=8231
export RELAY_STANDALONE=1 RELAY_PORT="$api"
./target/debug/"$name" > .local/api.log 2>&1 &
pids+=("$!")
curl -fsS --retry-connrefused --retry-delay 1 --retry 12 "http://127.0.0.1:$api/health/ready" > /dev/null 2>.local/startup.log || { echo "See .local/api.log"; exit 1; }
kill -0 "${pids[0]}"

unset API_KEY DATABASE_URL
node gateway.mjs &
pids+=("$!")
curl -fsS --retry-connrefused --retry-delay 1 --retry 5 "http://127.0.0.1:$ui/$name/" > /dev/null 2>>.local/startup.log
echo "Open http://127.0.0.1:$ui/$name/ and enter the key from .local/session. Ctrl+C to stop."
while true;do
 for pid in "${pids[@]}";do kill -0 "$pid" 2>/dev/null || { echo "Process stopped. See .local/*.log";exit 1;};done
 sleep 1
done
