# shellcheck shell=bash
#
# The stack: Postgres, an MQTT broker, and css-server, brought up the way the
# tiers below Tier 6 cannot -- as real processes talking to a real database.
#
# Sourced by run.sh, never executed.
#
# ---------------------------------------------------------------------------
# Why everything lives on the host's loopback
# ---------------------------------------------------------------------------
# `[server] bind_address = "127.0.0.1:4399"`. That is not a stylistic choice
# this suite can work around: a container-per-service layout with a network
# namespace each cannot reach a server bound to another namespace's loopback,
# and nothing in the suite would be able to say why. So every component either
# runs on the host directly or runs with `--network host`, and 127.0.0.1 means
# the same thing to all of them. It also means the ports are real ports on a
# real machine, which is why they are all overridable -- see the CSS_E2E_*_PORT
# variables below.
#
# ---------------------------------------------------------------------------
# Why css-server runs in a container here and as a host process under external
# ---------------------------------------------------------------------------
# The binaries are built in `rust:1.97-bookworm` and link libpq dynamically. The
# reaper guest is an Ubuntu template carrying podman, ZFS and rsync and no
# toolchain at all -- no libpq5, and no way to add one that would survive the
# next ephemeral session. So under podman/docker the server runs in a
# bookworm-slim image with libpq5, which is also what the shipping Dockerfile
# does.
#
# Under --provision=external there is by definition no engine, so it runs as a
# host process. That path is CI's, where the runner installs libpq-dev for the
# build anyway. Both paths are therefore exercised by something real on every
# push, rather than one of them being a fallback nobody runs.

# ---------------------------------------------------------------------------
# What the sourcing script must provide
# ---------------------------------------------------------------------------
# Declared rather than left implicit, the same way e2e/lib.sh declares its own.
# The check-unassigned-uppercase rule found every one of these referenced and
# never assigned, and it was right: this file's dependency on run.sh and on
# images.env was a convention nobody had written down.
#
# `OUT`, `ROOT`, `PROVISION`  come from run.sh, which assigns them after
#                             sourcing this file -- so these defaults are
#                             overwritten before any function here runs.
# `IMG_*`                     come from e2e/images.env.
OUT="${OUT:-}"
ROOT="${ROOT:-}"
PROVISION="${PROVISION:-}"
IMG_POSTGRES="${IMG_POSTGRES:-}"
IMG_MOSQUITTO="${IMG_MOSQUITTO:-}"
IMG_RUNTIME="${IMG_RUNTIME:-}"
IMG_NODE="${IMG_NODE:-}"

# Defaulting an image name to the empty string to satisfy a linter is exactly
# the kind of quieting that makes a later failure unreadable: without this,
# a missing `source images.env` becomes `podman run -d --network host ""`,
# which fails complaining about an invalid reference format rather than about
# the file that was not read. The defaults above are for the linter; this is
# for the human.
stack_require_images() {
  local v
  for v in IMG_POSTGRES IMG_MOSQUITTO IMG_RUNTIME IMG_NODE; do
    [[ -n ${!v} ]] || die "${v} is empty -- e2e/images.env was not sourced"
  done
}

STACK_DIR=""
PG_PORT="${CSS_E2E_PG_PORT:-5432}"
MQTT_PORT="${CSS_E2E_MQTT_PORT:-1883}"
# Templated into stack-config.toml rather than written there literally, so the
# namespace a stage publishes to and the one the server subscribes to cannot
# drift. A stage publishing into the wrong namespace does not error -- the
# message simply goes nowhere, and the assertion fails for a reason that looks
# like the product.
MQTT_NAMESPACE="${CSS_E2E_MQTT_NAMESPACE:-css-e2e}"
# Set by write_stack_config; the address a human types to reach this stack.
export STACK_HOST="127.0.0.1"
SERVER_PORT="${CSS_E2E_SERVER_PORT:-4399}"
# #120 (#139): /metrics binds to its own loopback listener, separate from
# SERVER_PORT. Distinct port so a scrape of it proves the separate listener is
# up rather than accidentally hitting the public one.
METRICS_PORT="${CSS_E2E_METRICS_PORT:-4392}"
SMTP_PORT="${CSS_E2E_SMTP_PORT:-2525}"
GROUPSIO_PORT="${CSS_E2E_GROUPSIO_PORT:-4390}"
STRIPE_PORT="${CSS_E2E_STRIPE_PORT:-4391}"
# The fake BAM! the visitors driver runs, that visitor name labels print to (#256).
BAM_PORT="${CSS_E2E_BAM_PORT:-4393}"
# Card encryption keys (#108). Fixed rather than generated so a failure
# reproduces from the logs, and defined here rather than only in stack-config.toml
# so the one set of values can be both substituted into the server's config and
# handed to the lease driver (which needs the device pepper) -- two copies that
# could drift would make a swipe fail to resolve for what is really a config bug.
CARDS_ENC_KEY="a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
CARDS_IDX_KEY="b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"
# Distinct from the index key on purpose: CardCipher refuses them equal, since
# this one is handed to every device and that one never leaves the server.
CARDS_DEVICE_PEPPER="c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3"

PG_USER="css_user"
PG_PASS="css_pass"
PG_DB="css"
# LATIN1 + C, per the hostile-start rationale in TESTING.md. Overridable so the
# nightly can run the harsher SQL_ASCII case without editing the suite.
PG_ENCODING="${CSS_E2E_DB_ENCODING:-LATIN1}"
# Not UTC. A suite that runs entirely in UTC proves nothing about timezone
# handling, and this application converts between a configured space timezone
# and UTC on every schedule comparison.
STACK_TZ="${CSS_E2E_TZ:-America/Chicago}"

C_PG="css-e2e-postgres"
C_MQTT="css-e2e-mosquitto"
C_SERVER="css-e2e-server"
IMG_SERVER_LOCAL="css-e2e-runtime:local"

# ---------------------------------------------------------------------------
# HTTP without curl
# ---------------------------------------------------------------------------
# The guest template carries no curl and no python3, and adding a dependency to
# every environment for the sake of a readiness probe is a poor trade. bash's
# /dev/tcp does the whole job for status-line assertions, and the stages that
# need real request bodies run their drivers in the pinned Node image, where
# fetch is a builtin.
#
# What this does NOT do: chunked decoding, redirects, TLS, or keep-alive. It
# sends HTTP/1.0 so the server closes the connection and `cat` terminates.

# http_status <path> [port] -- prints the numeric status, or nothing on failure.
http_status() {
  local path="$1" port="${2:-${SERVER_PORT}}" line
  line="$(http_head "${path}" "${port}" | head -1 || true)"
  printf '%s' "${line}" | awk '{print $2}'
}

# http_head <path> [port] -- prints the full response (headers and body).
http_head() {
  local path="$1" port="${2:-${SERVER_PORT}}"
  exec 3<>"/dev/tcp/127.0.0.1/${port}" 2>/dev/null || return 1
  printf 'GET %s HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n' "${path}" >&3
  cat <&3
  exec 3<&-
}

# tcp_open <port> -- true when something is listening.
tcp_open() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

# wait_for <label> <seconds> <command...> -- poll until the command succeeds.
wait_for() {
  local label="$1" limit="$2"
  shift 2
  local waited=0
  while ! "$@" >/dev/null 2>&1; do
    if [[ ${waited} -ge ${limit} ]]; then
      warn "${label}: still not ready after ${limit}s"
      return 1
    fi
    sleep 1
    waited=$((waited + 1))
  done
  log "  ${label} ready after ${waited}s"
  return 0
}

# ---------------------------------------------------------------------------
# Database access, read-only by construction
# ---------------------------------------------------------------------------
# The one place this suite is allowed to touch the database directly. Every row
# the tests assert on is created through the shipping HTTP API or the shipping
# CLI -- never inserted here -- because a test that seeds its own rows proves
# the schema accepts them and nothing about whether the application can produce
# them.
#
# PGOPTIONS makes that a property of the connection rather than a promise: the
# *server* refuses the write, so a `sql_ro "INSERT ..."` that slips in fails
# instead of silently working. e2e/lint.sh greps for any psql invocation outside
# this function, so the rule is enforced rather than documented.
# sql_ro <query> [database] -- defaults to the stack's own database. The second
# argument exists for the `toolpass` stage, which asserts against a scratch
# database on the same cluster (see scratch_db_create); it is still a read-only
# connection, so the rule above holds wherever it points.
sql_ro() {
  local query="$1" db="${2:-${PG_DB}}"
  if [[ ${PROVISION} == "external" ]]; then
    PGPASSWORD="${PG_PASS}" PGOPTIONS='-c default_transaction_read_only=on' \
      psql -h 127.0.0.1 -p "${PG_PORT}" -U "${PG_USER}" -d "${db}" -tAc "${query}"
  else
    pm exec \
      -e PGPASSWORD="${PG_PASS}" \
      -e PGOPTIONS='-c default_transaction_read_only=on' \
      "${C_PG}" psql -h 127.0.0.1 -p "${PG_PORT}" -U "${PG_USER}" -d "${db}" -tAc "${query}"
  fi
}

# ---------------------------------------------------------------------------
# A scratch database, for the one program whose job is writing to a database
# ---------------------------------------------------------------------------
# `toolpass-load` is an operator tool, not a service: it opens its own
# connection, runs the migrations and writes rows. Pointing it at the stack's
# database would leave a migration admin, its tools and its cards in the world
# every later stage asserts over, so it gets an empty database of its own on the
# same cluster -- which also means the stage is independent of where it sits in
# the order.
#
# This is the second and last psql invocation in the suite, and it is bounded so
# that it cannot become a hole in the no-backdoors rule above: it takes a *name*
# and never SQL, refuses any name outside `css_e2e_*` (so it cannot be pointed at
# ${PG_DB}), and issues exactly DROP DATABASE / CREATE DATABASE. What it hands
# back is empty; the program under test is the only thing that puts rows in it.
#
# Dropped and re-created rather than reused, so a second run inside one session
# tests a first load rather than inheriting the last one's rows -- which is the
# defect `pages` has today (#157).
#
# CREATE DATABASE copies template1, so the scratch database inherits the
# cluster's encoding and collation and is exactly as hostile as the real one.
scratch_db_create() {
  local name="$1"
  if [[ ! ${name} =~ ^css_e2e_[a-z0-9_]+$ ]]; then
    die "scratch_db_create: refusing the name ${name}; scratch databases are css_e2e_*"
  fi
  # Both statements in one invocation, and PGPASSWORD on its own continuation
  # line in the engine branch: that is the shape
  # checks/tests/both_driver_paths_pass_the_same_env.rs can read, and a branch it
  # cannot read is a branch nothing holds to the other one.
  if [[ ${PROVISION} == "external" ]]; then
    PGPASSWORD="${PG_PASS}" \
      psql -h 127.0.0.1 -p "${PG_PORT}" -U "${PG_USER}" -d "${PG_DB}" \
      -c "DROP DATABASE IF EXISTS ${name}" -c "CREATE DATABASE ${name}" >/dev/null
  else
    pm exec \
      -e PGPASSWORD="${PG_PASS}" \
      "${C_PG}" psql -h 127.0.0.1 -p "${PG_PORT}" -U "${PG_USER}" -d "${PG_DB}" \
      -c "DROP DATABASE IF EXISTS ${name}" -c "CREATE DATABASE ${name}" >/dev/null
  fi
}

# run_loader <database> <staged.sqlite> [extra flags...] -- one ToolPass load.
#
# Everything is passed on the command line in both branches, including the card
# keys, because the loader takes them either way and two branches handing one
# program two different worlds is what
# checks/tests/both_driver_paths_pass_the_same_env.rs exists to prevent. The
# sqlite path is the host path in both, which is why ${STACK_DIR} is mounted at
# its own absolute path as well as at /stack -- the same reason start_server
# does it.
run_loader() {
  local db="$1" sqlite="$2"
  shift 2
  local url="postgres://${PG_USER}:${PG_PASS}@127.0.0.1:${PG_PORT}/${db}"
  if [[ ${PROVISION} == "external" ]]; then
    "${ROOT}/e2e/artifacts/toolpass-load" \
      --sqlite "${sqlite}" \
      --database-url "${url}" \
      --encryption-key "${CARDS_ENC_KEY}" \
      --index-key "${CARDS_IDX_KEY}" \
      --device-pepper "${CARDS_DEVICE_PEPPER}" \
      "$@"
  else
    pm run --rm --network host \
      -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
      -v "${STACK_DIR}:${STACK_DIR}" \
      "${IMG_SERVER_LOCAL}" /artifacts/toolpass-load \
      --sqlite "${sqlite}" \
      --database-url "${url}" \
      --encryption-key "${CARDS_ENC_KEY}" \
      --index-key "${CARDS_IDX_KEY}" \
      --device-pepper "${CARDS_DEVICE_PEPPER}" \
      "$@"
  fi
}

# run_stripe_link [extra flags...] -- one run of the Stripe link import,
# against the stack's own database and the fake Stripe.
#
# Its database is ${PG_DB}, not a scratch one: the import links accounts that
# already exist, and the ones it is tested on are made through the API by the
# driver, as every other row here is. What it writes is only link rows. The
# key is a file, as on the real box, holding a fake key the sink ignores.
run_stripe_link() {
  local url="postgres://${PG_USER}:${PG_PASS}@127.0.0.1:${PG_PORT}/${PG_DB}"
  local key="${STACK_DIR}/stripe-link.key"
  printf 'sk_test_e2e_not_a_key\n' >"${key}"
  if [[ ${PROVISION} == "external" ]]; then
    "${ROOT}/e2e/artifacts/stripe-link" \
      --database-url "${url}" \
      --stripe-key-file "${key}" \
      --stripe-base-url "http://127.0.0.1:${STRIPE_PORT}" \
      "$@"
  else
    pm run --rm --network host \
      -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
      -v "${STACK_DIR}:${STACK_DIR}" \
      "${IMG_SERVER_LOCAL}" /artifacts/stripe-link \
      --database-url "${url}" \
      --stripe-key-file "${key}" \
      --stripe-base-url "http://127.0.0.1:${STRIPE_PORT}" \
      "$@"
  fi
}

# ---------------------------------------------------------------------------
# Bring-up
# ---------------------------------------------------------------------------
stack_paths() {
  stack_require_images
  STACK_DIR="${OUT}/stack"
  mkdir -p "${STACK_DIR}" "${OUT}/logs"
}

stack_rm_quiet() {
  [[ ${PROVISION} == "external" ]] && return 0
  local c
  for c in "${C_RECORDER}" "${C_SERVER}" "${C_MQTT}" "${C_PG}"; do
    pm rm -f "${c}" >/dev/null 2>&1 || true
  done
  return 0
}

# The data directory. Placed on reaper's rollback dataset when there is one, so
# `reset` returns the cluster to the moment before css-server first connected,
# and left in the run directory when there is not, so CI is unaffected.
stack_pgdata() {
  if [[ -n ${REAPER_STATE:-} ]]; then
    printf '%s' "${REAPER_STATE}/pgdata"
  else
    printf '%s' "${STACK_DIR}/pgdata"
  fi
}

start_postgres() {
  local pgdata
  pgdata="$(stack_pgdata)"

  # The postgres image drops to uid 999 and refuses a PGDATA it does not own,
  # exiting immediately with a message that reads like a corrupt volume. Naming
  # the ownership here means that failure never happens.
  mkdir -p "${pgdata}"
  if [[ ${PROVISION} != "external" ]]; then
    # Rootless podman maps the container's 999 to a subuid of the invoking
    # user, so chown-ing to 999 on the host is wrong under rootless and right
    # under docker. --userns=keep-id:uid=999,gid=999 would be the tidy answer
    # but is podman-only. Instead the directory is world-writable and the
    # image's own initdb sets the modes it wants; PGDATA is scratch state that
    # is destroyed with the session.
    chmod 0777 "${pgdata}"
  fi

  # POSTGRES_INITDB_ARGS is only honoured when PGDATA is empty: the image runs
  # initdb once and never again. So a PGDATA that already exists pins the
  # cluster's encoding forever, and asking for a different one does nothing.
  #
  # That is not hypothetical here, it is the normal case. `reaper test` is
  # sync -> build -> reset -> run, and reset rolls tank/state back to the
  # @pristine snapshot -- which holds whatever encoding the cluster was first
  # built with. `reaper test --profile utf8` on a session that had already run
  # LATIN1 came up LATIN1, while this function's log line cheerfully announced
  # UTF8, because it printed the request rather than the result.
  #
  # schema/encoding catches the mismatch and did. But a check that fires on
  # every run of a profile that cannot work is not a knob, so: if the existing
  # cluster was built for a different encoding, discard it and let initdb run
  # again. PGDATA is scratch state destroyed with the session, which is what
  # makes this safe.
  #
  # The marker lives beside PGDATA rather than inside it, because initdb
  # refuses a directory that is not empty.
  #
  # In practice it is never found, and the rebuild therefore happens on every
  # run. @pristine is taken once and reaper does not re-take it, so the
  # rollback always restores a PGDATA from before this marker existed. That was
  # measured, not assumed: two consecutive default-profile runs both logged
  # "an unrecorded encoding".
  #
  # Left as it is rather than moved somewhere that survives a rollback. The
  # rebuild costs about a second -- postgres went from ready-after-1s to
  # ready-after-2s -- and the alternative is a marker on a dataset the rollback
  # does not cover, which can then disagree with the cluster it describes. An
  # unconditional rebuild cannot. The consequence worth knowing is that the
  # state rollback no longer does anything for PGDATA specifically; every run
  # gets a genuinely fresh cluster, which is what the snapshot was approximating
  # anyway.
  #
  # schema/encoding is the guarantee regardless: it asks the running server
  # what the encoding actually is, and it is what caught this whole class.
  local marker="${pgdata%/}.encoding"
  local existing=""
  [[ -f ${marker} ]] && existing="$(cat "${marker}" 2>/dev/null || true)"

  if [[ -n $(ls -A "${pgdata}" 2>/dev/null || true) && ${existing} != "${PG_ENCODING}" ]]; then
    log "PGDATA was built as ${existing:-an unrecorded encoding}; rebuilding it for ${PG_ENCODING}"
    # Guarded: this is an rm -rf, and the only path it may ever take is the one
    # stack_pgdata composes.
    case "${pgdata}" in
      */pgdata) rm -rf "${pgdata}" ;;
      *)
        echo "refusing to remove ${pgdata}: not a pgdata directory" >&2
        exit 1
        ;;
    esac
    mkdir -p "${pgdata}"
    [[ ${PROVISION} != "external" ]] && chmod 0777 "${pgdata}"
  fi
  printf '%s' "${PG_ENCODING}" >"${marker}"

  log "starting postgres (requested encoding=${PG_ENCODING}, locale=C, TZ=${STACK_TZ})"
  pm run -d --name "${C_PG}" --network host \
    -e POSTGRES_USER="${PG_USER}" \
    -e POSTGRES_PASSWORD="${PG_PASS}" \
    -e POSTGRES_DB="${PG_DB}" \
    -e POSTGRES_INITDB_ARGS="--encoding=${PG_ENCODING} --lc-collate=C --lc-ctype=C" \
    -e PGDATA=/var/lib/postgresql/e2e \
    -e TZ="${STACK_TZ}" \
    -e PGTZ="${STACK_TZ}" \
    -v "${pgdata}:/var/lib/postgresql/e2e" \
    "${IMG_POSTGRES}" \
    -c port="${PG_PORT}" \
    -c max_connections=200 \
    >/dev/null
}

start_mosquitto() {
  cat >"${STACK_DIR}/mosquitto.conf" <<EOF
# Written by e2e/stack.sh. Mosquitto 2 refuses anonymous connections and binds
# only to loopback unless told otherwise; both are correct defaults and both
# have to be stated here, or css-server's boot fails with a broker error that
# reads like a configuration fault in the application.
listener ${MQTT_PORT} 127.0.0.1
allow_anonymous true
log_dest stdout
EOF
  log "starting mosquitto on ${MQTT_PORT}"

  # Under --provision=external there is no engine, so the broker runs as a host
  # process. That path is CI's, and it exists rather than the alternative --
  # switching edge_enabled off there -- because `MqttService::new` connects
  # during boot and `main.rs` propagates the failure. Turning it off in one
  # environment would mean CI never executes the boot path most likely to break,
  # and the first anybody heard of a regression would be a session run or a
  # deployment.
  #
  # A service container cannot do this job: mosquitto 2 binds to loopback inside
  # its own namespace unless told otherwise, and a GitHub service container
  # takes no command override with which to point one at a config file.
  #
  # On Ubuntu 26.04 the apparmor package confines /usr/sbin/mosquitto to
  # /etc/mosquitto, so a host broker cannot read the config written here unless
  # a local AppArmor rule allows it. CI adds that rule; see css-ci.yml.
  if [[ ${PROVISION} == "external" ]]; then
    command -v mosquitto >/dev/null 2>&1 \
      || die "--provision=external needs mosquitto on PATH (apt-get install mosquitto)"
    mosquitto -c "${STACK_DIR}/mosquitto.conf" >"${OUT}/logs/mosquitto.log" 2>&1 &
    echo $! >"${STACK_DIR}/mosquitto.pid"
    return 0
  fi

  pm run -d --name "${C_MQTT}" --network host \
    -v "${STACK_DIR}/mosquitto.conf:/mosquitto/config/mosquitto.conf:ro" \
    "${IMG_MOSQUITTO}" \
    >/dev/null
}

stop_mosquitto() {
  if [[ -f "${STACK_DIR}/mosquitto.pid" ]]; then
    kill "$(cat "${STACK_DIR}/mosquitto.pid")" 2>/dev/null || true
    rm -f "${STACK_DIR}/mosquitto.pid"
    return 0
  fi

  # The container path. This used to be missing, which made stop_mosquitto a
  # silent no-op under the default provisioning -- fine while its only caller
  # was teardown (stack_rm_quiet removes the container anyway), and wrong the
  # moment a stage wanted to take the broker away and give it back.
  #
  # `rm -f` and not `stop`: start_mosquitto creates by name, so a merely stopped
  # container of the same name makes the restart collide.
  [[ ${PROVISION} == "external" ]] && return 0
  pm rm -f "${C_MQTT}" >/dev/null 2>&1 || true
  return 0
}

# Publish one MQTT message, from wherever the broker actually is.
#
# The host has no mosquitto_pub under container provisioning -- the broker is an
# image -- so the publish runs inside the broker's own container there, and on
# the host under --provision=external where the broker is a host process.
# A third argument of `retain` publishes with the retain flag set: the broker
# then replays the message to every later subscriber as if it were fresh, which
# is exactly the trap the bridge stage exists to prove the bridge does not fall
# into. Everything else about the call is unchanged.
mqtt_pub() {
  local topic="$1" payload="$2"
  # An array, not a string: "${retain[@]}" expands to nothing or to -r, with
  # no unquoted expansion for shellcheck to object to and nothing to disable.
  local -a retain=()
  [[ ${3:-} == "retain" ]] && retain=(-r)
  if [[ ${PROVISION} == "external" ]]; then
    command -v mosquitto_pub >/dev/null 2>&1 || return 1
    mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" "${retain[@]}" -t "${topic}" -m "${payload}" 2>/dev/null
  else
    pm exec "${C_MQTT}" mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" "${retain[@]}" \
      -t "${topic}" -m "${payload}" >/dev/null 2>&1
  fi
}

# Capture everything published on one topic for a bounded number of seconds.
#
# Same split as mqtt_pub, for the same reason: under container provisioning the
# host has no mosquitto client, so the subscribe runs inside the broker's own
# container.
#
# `-W` is what makes this usable as an oracle rather than a hang. The lease
# stage needs to assert that messages STOPPED arriving, and a subscriber with no
# deadline cannot express that -- it would block forever on exactly the outcome
# the test is looking for. mosquitto_sub exits non-zero when the window elapses
# without `-C` being satisfied, which is the normal case here, so the status is
# deliberately discarded: emptiness is a result, not an error.
#
# An optional fourth argument is a message count: the capture then ends as soon
# as that many have arrived, with <secs> only the deadline. For a window that
# waits on messages the stage itself caused, where a fixed window races the
# exec latency of the publishes: on a loaded guest two back-to-back publishes
# have landed 3.7 s apart, and the signed-wire stage's 4 s hello window closed
# before the second device's hello was sent.
mqtt_sub() {
  local topic="$1" secs="$2" out="$3"
  local -a count=()
  [[ -n ${4:-} ]] && count=(-C "$4")
  : >"${out}"
  if [[ ${PROVISION} == "external" ]]; then
    command -v mosquitto_sub >/dev/null 2>&1 || return 1
    mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" -t "${topic}" -W "${secs}" "${count[@]}" \
      >"${out}" 2>/dev/null || true
  else
    pm exec "${C_MQTT}" mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" \
      -t "${topic}" -W "${secs}" "${count[@]}" >"${out}" 2>/dev/null || true
  fi
  return 0
}

# ---------------------------------------------------------------------------
# The timeline: every message, with the time the broker delivered it
# ---------------------------------------------------------------------------
# mqtt_sub's windows are clocked by the shell: a window opens when an exec has
# started a subscriber, and closes -W seconds later. Where the system under
# test runs a timer of its own -- a 3 s start delay, a 10 s loss debounce --
# that window races it, and on a loaded guest the exec latency wins: the lease
# stage's 2 s window "inside" a 3 s delay ran a second past it (#234's class).
#
# So a stage that asserts against a timer records instead. One subscriber on
# every topic, for the whole stage, each line
#
#   <unix seconds.nanoseconds> TAB <retained 0|1> TAB <topic> TAB <payload>
#
# stamped by mosquitto_sub as each message arrives. The drivers judge the
# timeline against the stage's OWN messages in it -- the confirm, the stop,
# the reading -- so exec latency moves a window's edges and the events inside
# it together, and cannot move one past the other. And where the stage must
# itself act inside a timer, it waits for the event that starts it
# (timeline_wait) rather than sleeping.
#
# Under container provisioning the recorder is a container of its own, and
# `logs -f` streams its output to the host as it arrives; mosquitto_sub flushes
# per message, so a wait sees a line within a fraction of a second.
C_RECORDER="css-e2e-recorder"

# timeline_start <file> -- start recording; returns once a line has arrived,
# so nothing the stage does next can precede the recording. Leases are
# published twice a second while an edge runs, so a stage with an edge up
# never waits long; one without fails this after 20 s, loudly.
timeline_start() {
  local out="$1" fmt=$'%U\t%r\t%t\t%p'
  timeline_stop
  : >"${out}"
  if [[ ${PROVISION} == "external" ]]; then
    command -v mosquitto_sub >/dev/null 2>&1 || return 1
    mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" -t '#' -F "${fmt}" >"${out}" 2>/dev/null &
    echo $! >"${STACK_DIR}/recorder.pid"
  else
    pm run -d --rm --name "${C_RECORDER}" --network host "${IMG_MOSQUITTO}" \
      mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" -t '#' -F "${fmt}" >/dev/null || return 1
    pm logs -f "${C_RECORDER}" >"${out}" 2>/dev/null &
    echo $! >"${STACK_DIR}/recorder.pid"
  fi
  wait_for "the timeline recorder" 20 test -s "${out}"
}

timeline_stop() {
  if [[ -f "${STACK_DIR}/recorder.pid" ]]; then
    kill "$(cat "${STACK_DIR}/recorder.pid")" 2>/dev/null || true
    rm -f "${STACK_DIR}/recorder.pid"
  fi
  [[ ${PROVISION} == "external" ]] && return 0
  pm rm -f "${C_RECORDER}" >/dev/null 2>&1 || true
  return 0
}

# timeline_mark <file> <name> -- note how far the timeline has got, before an
# action, as "<name> TAB <lines so far>" in <file>.marks. Taken BEFORE the
# action, so everything the action causes lies after it; the drivers find the
# action's own message as the first match past its mark. A line counts, not a
# clock, so a mark cannot be wrong about order.
timeline_mark() {
  printf '%s\t%s\n' "$2" "$(timeline_lines "$1")" >>"$1.marks"
}

# timeline_lines <file> -- how many lines the timeline holds now: where a
# timeline_wait for an action's consequences starts, read before the action.
timeline_lines() {
  local n
  n="$(wc -l <"$1")"
  printf '%s' "${n// /}"
}

# timeline_wait <label> <seconds> <file> <after-line> <topic> [substring...]
# -- wait for the first line past <after-line> on exactly <topic> whose
# payload contains every substring, and print its line number, which a
# following wait can start from. A pacing tool only: it says when to act, and
# the drivers judge what happened from the timeline itself. Non-zero, with a
# warning, when the deadline passes; the stage carries on and the driver's
# verdict names what was missing.
timeline_wait() {
  local label="$1" secs="$2" out="$3" after="$4" topic="$5"
  shift 5
  local deadline=$((SECONDS + secs)) hit
  while :; do
    hit="$(awk -F '\t' -v after="${after}" -v topic="${topic}" '
      BEGIN { n = ARGC; for (i = 1; i < n; i++) { need[i] = ARGV[i]; delete ARGV[i] }; k = n - 1 }
      NR > after && $3 == topic {
        p = $0; sub(/^[^\t]*\t[^\t]*\t[^\t]*\t/, "", p)
        for (i = 1; i <= k; i++) if (index(p, need[i]) == 0) next
        print NR; exit
      }' "$@" <"${out}")"
    if [[ -n ${hit} ]]; then
      printf '%s' "${hit}"
      return 0
    fi
    if ((SECONDS >= deadline)); then
      warn "${label}: not seen after ${secs}s"
      return 1
    fi
    sleep 0.2
  done
}

# Somewhere for the mailer to deliver.
#
# A host process in BOTH provisioning modes, unlike mosquitto, and the asymmetry
# is worth a sentence: mosquitto needs a container under podman because it is
# not installed on the host, whereas css-smtp-sink is built from this repository
# into e2e/artifacts alongside css-server. There is nothing to pull and no image
# to pin, which is the whole reason it exists as an in-repo binary rather than
# as a mail-catcher image -- the same reasoning as css-webhook-recvr.
#
# Bound to loopback: it accepts and stores anything sent to it, so it has no
# business being reachable from off the machine.
# Who is listening on a local TCP port: prints "<pid> <command>" or nothing.
#
# Three tools because this runs on three systems: `ss` on the Linux guest,
# `lsof` on a developer's machine, `sockstat` on FreeBSD. The command is the
# process's argument list, which is how a css-smtp-sink is told apart from
# whatever else might hold the port: the binary is started by its path, so the
# path's last element is in there. (Not the kernel's short command name: for a
# script that is the interpreter on one of these systems and the script on the
# others, and the self-test's stand-in is a script.)
listener_on_port() {
  local port="$1" pid=""
  if command -v ss >/dev/null 2>&1; then
    pid=$(ss -ltnpH "sport = :${port}" 2>/dev/null | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -1)
  fi
  if [[ -z ${pid} ]] && command -v lsof >/dev/null 2>&1; then
    pid=$(lsof -nP -iTCP:"${port}" -sTCP:LISTEN -t 2>/dev/null | head -1)
  fi
  if [[ -z ${pid} ]] && command -v sockstat >/dev/null 2>&1; then
    pid=$(sockstat -4 -l -p "${port}" 2>/dev/null | awk -v p=":${port}" '$6 ~ p"$" {print $3; exit}')
  fi
  [[ -n ${pid} ]] || return 1
  printf '%s %s\n' "${pid}" "$(ps -o args= -p "${pid}" 2>/dev/null)"
}

port_closed() { ! tcp_open "$1"; }

# A css-smtp-sink holding SMTP_PORT that this run did not start: stop it.
#
# #187: a run that dies between `up` and `down` loses its pid file, and the sink
# it started keeps the port with that run's certificate. The next run's sink
# then fails to bind -- one line in its log that nothing read -- and the server,
# trusting the NEW certificate, refuses the OLD sink: 344 "certificate verify
# failed" lines and three mail stages red for a cause three stages earlier.
# Only a css-smtp-sink is stopped here. Anything else on the port is somebody
# else's, and the caller refuses rather than guesses.
stop_stale_smtp_sink() {
  local owner pid args
  owner=$(listener_on_port "${SMTP_PORT}") || return 0
  pid=${owner%% *}
  args=${owner#* }
  case "${args}" in
    *css-smtp-sink*)
      warn "a css-smtp-sink from an earlier run (pid ${pid}) still holds ${SMTP_PORT}; its run died between up and down and left no pid file. Stopping it (#187)."
      kill "${pid}" 2>/dev/null || true
      if ! wait_for "port ${SMTP_PORT} to free" 10 port_closed "${SMTP_PORT}"; then
        kill -9 "${pid}" 2>/dev/null || true
        wait_for "port ${SMTP_PORT} to free" 5 port_closed "${SMTP_PORT}" || return 1
      fi
      ;;
    *)
      warn "something that is not css-smtp-sink (pid ${pid}: ${args:-unknown}) is listening on ${SMTP_PORT}; the sink cannot bind there. Stop it, or set CSS_E2E_SMTP_PORT."
      return 1
      ;;
  esac
}

start_smtp_sink() {
  log "starting css-smtp-sink on ${SMTP_PORT}"
  mkdir -p "${STACK_DIR}/mail"

  # The port must be ours before anything is started on it; see the function.
  stop_stale_smtp_sink || return 1

  # A throwaway certificate for STARTTLS, generated per run.
  #
  # `use_tls = true` on 587 is what a real deployment uses, and it is the branch
  # of MailService::transport most likely to break against a real relay --
  # certificate verification, the upgrade handshake, and lettre's Tls::Required
  # refusing to fall back. Without a certificate here that path would be
  # "covered" by a unit test asserting which enum variant gets picked, which is
  # a different claim entirely.
  #
  # The SAN is the IP because that is what [email] host names and what lettre
  # will verify against; a CN-only certificate is not accepted by OpenSSL 3.
  # Two days of validity because nothing should ever reuse it, and it never
  # leaves this machine.
  openssl req -x509 -newkey rsa:2048 -sha256 -days 2 -nodes \
    -keyout "${STACK_DIR}/smtp-key.pem" \
    -out "${STACK_DIR}/smtp-cert.pem" \
    -subj "/CN=127.0.0.1" \
    -addext "subjectAltName=IP:127.0.0.1,DNS:localhost" \
    >"${OUT}/logs/smtp-cert.log" 2>&1 \
    || die "could not generate the SMTP sink's certificate; see logs/smtp-cert.log"

  SMTP_SINK_BIND="127.0.0.1:${SMTP_PORT}" \
    SMTP_SINK_MAILDIR="${STACK_DIR}/mail" \
    SMTP_SINK_TLS_CERT="${STACK_DIR}/smtp-cert.pem" \
    SMTP_SINK_TLS_KEY="${STACK_DIR}/smtp-key.pem" \
    "${ROOT}/e2e/artifacts/css-smtp-sink" >"${OUT}/logs/smtp-sink.log" 2>&1 &
  local pid=$!
  echo "${pid}" >"${STACK_DIR}/smtp-sink.pid"

  # It came up, and it is OURS that answers: a port that answers is not proof
  # by itself, which is the whole of #187. The process this function started
  # must still be alive once the port is open.
  if ! wait_for "css-smtp-sink" 20 tcp_open "${SMTP_PORT}" || ! kill -0 "${pid}" 2>/dev/null; then
    warn "css-smtp-sink did not come up on ${SMTP_PORT}: $(tail -3 "${OUT}/logs/smtp-sink.log" 2>/dev/null | tr '\n' ' ')"
    return 1
  fi
}

stop_smtp_sink() {
  if [[ -f "${STACK_DIR}/smtp-sink.pid" ]]; then
    kill "$(cat "${STACK_DIR}/smtp-sink.pid")" 2>/dev/null || true
    rm -f "${STACK_DIR}/smtp-sink.pid"
  fi
  # By port as well as by pid file (#187): the pid file is exactly what a run
  # that died between up and down does not leave behind.
  stop_stale_smtp_sink || true
}

# The Groups.io destination. A plain HTTP sink, so unlike css-smtp-sink it needs
# no certificate; a host process in both provisioning modes, like the other
# in-repo sinks. State is in-memory and control endpoints let the driver seed and
# read the fake group's roster.
start_groupsio_sink() {
  log "starting css-groupsio-sink on ${GROUPSIO_PORT}"
  GROUPSIO_SINK_BIND="127.0.0.1:${GROUPSIO_PORT}" \
    "${ROOT}/e2e/artifacts/css-groupsio-sink" >"${OUT}/logs/groupsio-sink.log" 2>&1 &
  echo $! >"${STACK_DIR}/groupsio-sink.pid"
}

stop_groupsio_sink() {
  if [[ -f "${STACK_DIR}/groupsio-sink.pid" ]]; then
    kill "$(cat "${STACK_DIR}/groupsio-sink.pid")" 2>/dev/null || true
    rm -f "${STACK_DIR}/groupsio-sink.pid"
  fi
}

# The Stripe stand-in for the stripe stage: answers the checkout/portal/invoices
# calls the membership module makes, and holds paid invoices for the poll path.
start_stripe_sink() {
  log "starting css-stripe-sink on ${STRIPE_PORT}"
  STRIPE_SINK_BIND="127.0.0.1:${STRIPE_PORT}" \
    "${ROOT}/e2e/artifacts/css-stripe-sink" >"${OUT}/logs/stripe-sink.log" 2>&1 &
  echo $! >"${STACK_DIR}/stripe-sink.pid"
}

stop_stripe_sink() {
  if [[ -f "${STACK_DIR}/stripe-sink.pid" ]]; then
    kill "$(cat "${STACK_DIR}/stripe-sink.pid")" 2>/dev/null || true
    rm -f "${STACK_DIR}/stripe-sink.pid"
  fi
}

# The runtime image: the shipping Dockerfile's runtime stage, minus the parts
# that only matter in production. Built here rather than pulled because there is
# no published image carrying these binaries, and built from a digest-pinned
# base so the only unpinned bytes are the apt packages.
#
# `git` is not a production convenience -- it is a runtime dependency of the
# pages service, which shells out to clone and pull the wiki and site
# repositories. It was absent here, so a stack could not have served a wiki even
# if one had been configured, and the pages pipeline had no coverage at all.
# That is how #81 shipped a navigation that silently discarded sixty of
# sixty-seven pages. `checks/tests/the_stack_runtime_matches_the_shipping_image.rs`
# now holds the two package lists to each other.
build_runtime_image() {
  cat >"${STACK_DIR}/Containerfile" <<EOF
FROM ${IMG_RUNTIME}
RUN apt-get update \\
 && apt-get install -y --no-install-recommends libpq5 ca-certificates tzdata git \\
 && rm -rf /var/lib/apt/lists/*
EOF
  log "building the runtime image"
  pm build -t "${IMG_SERVER_LOCAL}" -f "${STACK_DIR}/Containerfile" "${STACK_DIR}" \
    >"${OUT}/logs/runtime-image.log" 2>&1
}

# ---------------------------------------------------------------------------
# The stack's configuration
# ---------------------------------------------------------------------------
# Written here in full rather than derived from server/config.toml, because the
# tracked file is somebody's working configuration and a suite that inherits it
# reports different results on different checkouts. Every value the tiers depend
# on -- the profile fields the toolguard and door tiers read, registration being
# open, the initial-setup admin address, the timezone -- is stated where a
# failing assertion can be traced back to it.
write_stack_config() {
  # Where the server listens, and what it calls itself.
  #
  # Both default to 127.0.0.1, so the substitutions below are no-ops and the
  # battery's config is byte-identical to what it has always been. `devlive`
  # sets CSS_E2E_BIND=0.0.0.0 to make the instance reachable off the box; that
  # is a development convenience and never a test configuration, because a
  # loopback-only stack is one fewer thing a test run can collide with.
  #
  # CSS_E2E_HOST is what the server writes into its own URLs (site_url, the
  # door QR template, CORS). Binding 0.0.0.0 does not tell it which address a
  # human will type, so when it is not given we ask the routing table for the
  # address this machine uses to reach the world.
  local bind host
  bind="${CSS_E2E_BIND:-127.0.0.1}"
  host="${CSS_E2E_HOST:-}"
  if [[ -z ${host} ]]; then
    if [[ ${bind} == "0.0.0.0" ]]; then
      host="$(ip -4 route get 1.1.1.1 2>/dev/null \
        | awk '{for (i = 1; i <= NF; i++) if ($i == "src") { print $(i + 1); exit }}')"
      host="${host:-127.0.0.1}"
    else
      host="${bind}"
    fi
  fi
  export STACK_HOST="${host}"

  # A wiki repository the stack can actually serve, built here rather than
  # cloned from anywhere. The pages pipeline had no end-to-end coverage at all
  # until now -- #81 shipped a navigation that silently dropped sixty of
  # sixty-seven pages, and nothing in the battery could have noticed, because
  # the stack deliberately named no repository.
  #
  # Local, so no bring-up touches the network. Inside STACK_DIR, so it is
  # visible both to a server running as a host binary (external provisioning)
  # and to one in a container, where STACK_DIR is bind-mounted at /stack.
  make_wiki_fixture

  # Substituted from e2e/stack-config.toml, which is valid TOML on disk and is
  # parsed by server/tests/stack_config_parses.rs before any stack exists.
  sed \
    -e "s|@WIKI_REPO@|${STACK_DIR}/wiki-fixture|g" \
    -e "s|@CHECKOUT_DIR@|${STACK_DIR}|g" \
    -e "s|@SERVER_PORT@|${SERVER_PORT}|g" \
    -e "s|@METRICS_PORT@|${METRICS_PORT}|g" \
    -e "s|@STACK_TZ@|${STACK_TZ}|g" \
    -e "s|@CARDS_ENC_KEY@|${CARDS_ENC_KEY}|g" \
    -e "s|@CARDS_IDX_KEY@|${CARDS_IDX_KEY}|g" \
    -e "s|@CARDS_DEVICE_PEPPER@|${CARDS_DEVICE_PEPPER}|g" \
    -e "s|@PG_USER@|${PG_USER}|g" \
    -e "s|@PG_PASS@|${PG_PASS}|g" \
    -e "s|@PG_PORT@|${PG_PORT}|g" \
    -e "s|@PG_DB@|${PG_DB}|g" \
    -e "s|@MQTT_PORT@|${MQTT_PORT}|g" \
    -e "s|@MQTT_NAMESPACE@|${MQTT_NAMESPACE}|g" \
    -e "s|@SMTP_PORT@|${SMTP_PORT}|g" \
    -e "s|@GROUPSIO_PORT@|${GROUPSIO_PORT}|g" \
    -e "s|@STRIPE_PORT@|${STRIPE_PORT}|g" \
    -e "s|@BAM_PORT@|${BAM_PORT}|g" \
    -e "s|^bind_address = \"127\.0\.0\.1:|bind_address = \"${bind}:|" \
    -e "s|http://127\.0\.0\.1:|http://${host}:|g" \
    "${ROOT}/e2e/stack-config.toml" >"${STACK_DIR}/config.toml"

  # A token that survived substitution would reach the server as literal text
  # and produce a parse error naming a line rather than a variable.
  if grep -q "@[A-Z_]*@" "${STACK_DIR}/config.toml"; then
    die "unsubstituted token in the stack config: $(grep -o "@[A-Z_]*@" "${STACK_DIR}/config.toml" | sort -u | tr '\n' " ")"
  fi
}

# The stack directory is mounted read-WRITE, and that is a decision rather than
# an oversight.
#
# It began read-only, and the read-only mount did catch something: it turned
# `AppConfig::from_file`'s silent rewrite-and-exit(0) into a visible error. But
# it also broke `update_profile_config`, which writes `profiles_enabled` back to
# the config file after committing the version row -- so the admin path the
# contract stage exists to assert answered 500 for a reason that was the
# fixture's.
#
# Protecting the file by making it unwritable is protection by accident. The
# restart stage now asserts the file's contents are unchanged after a boot,
# which is the same protection stated deliberately and survives the file being
# writable for the reasons it has to be.
# A git repository with markdown nested two deep, which is the shape #81 got
# wrong: folders with no same-named page at the root had their contents
# discarded from the navigation entirely.
#
# TOOLS/ has no TOOLS.md on purpose. That is the condition under which the old
# builder dropped everything beneath it, so a fixture without it would pass on
# the code that shipped the bug.
# make_wiki_fixture [generation] -- the wiki repository the stack serves.
#
# `rm -rf` then `git init` gives a BRAND NEW history every call, which is not
# incidental: it is what makes the second generation a force-push, a squash, or
# a re-created repository as far as the server's checkout is concerned. #157 was
# the service being unable to recover from exactly that, and `stage_pages` now
# drives it on purpose rather than discovering it on a second run of the gate.
#
# Generation 1 is what bring-up builds and the pages tier's first phase asserts.
# Generation 2 swaps one page for another and KEEPS THE PAGE COUNT, so that a
# count cannot pass for a check -- it would have been satisfied on the defect,
# where the refresh failed and the old four stayed served, and on an empty wiki
# only by accident.
make_wiki_fixture() {
  local generation="${1:-1}"
  local repo="${STACK_DIR}/wiki-fixture"
  rm -rf "${repo}"
  mkdir -p "${repo}/TOOLS/LASERS"

  printf '# Wiki Index\n\nTop level.\n' >"${repo}/INDEX.md"
  printf '# Muse\n\nA laser cutter.\n' >"${repo}/TOOLS/LASERS/MUSE.md"
  printf '# Lasers\n\nThe laser bay.\n' >"${repo}/TOOLS/LASERS/INDEX.md"
  # The one page that differs between the generations. TOOLS/ still has no
  # TOOLS.md either way, which is the condition #81's navigation builder
  # dropped, so the second generation tests the same shape as the first.
  if [[ ${generation} == "1" ]]; then
    printf '# Lathe\n\nA lathe.\n' >"${repo}/TOOLS/LATHE.md"
  else
    printf '# Mill\n\nA mill.\n' >"${repo}/TOOLS/MILL.md"
  fi

  # git is not guaranteed on the host. reaper's guest has none -- which is why
  # preflight's artifacts/commit-matches-tree skips there -- while CI's runner
  # does. The runtime image carries git either way (see build_runtime_image), so
  # borrow it when the host cannot supply one.
  #
  # Branching on "is there a git here" rather than on how the stack was
  # provisioned, deliberately: two branches describing one world is what
  # checks/tests/both_driver_paths_pass_the_same_env.rs exists to catch.
  local -a fixture_git
  if command -v git >/dev/null 2>&1; then
    fixture_git=(git -C "${repo}")
  elif [[ -n ${ENGINE:-} ]]; then
    fixture_git=("${ENGINE}" run --rm -v "${repo}:${repo}" -w "${repo}" "${IMG_SERVER_LOCAL}" git)
  else
    die "no git on this host and no container engine to borrow one from; the wiki fixture cannot be built"
  fi

  "${fixture_git[@]}" init -q --initial-branch=main
  "${fixture_git[@]}" config user.email "stack@e2e.invalid"
  "${fixture_git[@]}" config user.name "Stack Fixture"
  "${fixture_git[@]}" add -A
  "${fixture_git[@]}" -c commit.gpgsign=false commit -q -m "wiki fixture"

  # Asserted, not assumed, and this is not a hypothetical precaution: the first
  # version of this function logged "built wiki fixture (4 pages, nested two
  # deep)" unconditionally. On a host without git every command above failed,
  # the line was printed anyway, and the server's clone failed four stages later
  # naming a path rather than a cause. A helper that reports success it did not
  # verify is worse than one that does nothing.
  if [[ ! -e "${repo}/.git/HEAD" ]]; then
    die "the wiki fixture at ${repo} is not a git repository, so css-server cannot clone it"
  fi
  log "built wiki fixture at ${repo} (generation ${generation}, 4 pages, nested two deep)"
}

start_server() {
  local frontend="${ROOT}/frontend/dist"
  log "starting css-server on ${SERVER_PORT}"
  if [[ ${PROVISION} == "external" ]]; then
    CONFIG_PATH="${STACK_DIR}/config.toml" \
      FRONTEND_PATH="${frontend}" \
      RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
      TZ="${STACK_TZ}" \
      SSL_CERT_FILE="${STACK_DIR}/smtp-cert.pem" \
      "${ROOT}/e2e/artifacts/css-server" >"${OUT}/logs/css-server.log" 2>&1 &
    echo $! >"${STACK_DIR}/server.pid"
  else
    pm run -d --name "${C_SERVER}" --network host \
      -e CONFIG_PATH=/stack/config.toml \
      -e FRONTEND_PATH=/frontend \
      -e RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
      -e TZ="${STACK_TZ}" \
      -e SSL_CERT_FILE=/stack/smtp-cert.pem \
      -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
      -v "${STACK_DIR}:/stack" \
      `# Also at its own absolute path, not only at /stack. The generated` \
      `# config names the wiki fixture and the checkout directory by host` \
      `# path, and write_stack_config must not branch on provisioning to say` \
      `# it two ways -- checks/tests/both_driver_paths_pass_the_same_env.rs` \
      `# exists because two branches describing one world is how they drift.` \
      -v "${STACK_DIR}:${STACK_DIR}" \
      -v "${frontend}:/frontend:ro" \
      "${IMG_SERVER_LOCAL}" /artifacts/css-server \
      >/dev/null
  fi
}

stop_server() {
  if [[ ${PROVISION} == "external" ]]; then
    if [[ -f "${STACK_DIR}/server.pid" ]]; then
      kill "$(cat "${STACK_DIR}/server.pid")" 2>/dev/null || true
      rm -f "${STACK_DIR}/server.pid"
    fi
  else
    pm rm -f "${C_SERVER}" >/dev/null 2>&1 || true
  fi
}

# Server logs, wherever they went. Appended rather than overwritten so a
# restart does not destroy the boot the previous stage asserted on.
collect_server_log() {
  if [[ ${PROVISION} != "external" ]]; then
    pm logs "${C_SERVER}" >>"${OUT}/logs/css-server.log" 2>&1 || true
  fi
}

# The running edge's log, as a file a stage can poll.
#
# Under container provisioning nothing reaches ${OUT}/logs/css-edge.log until
# stop_edge runs `pm logs`, so a stage that waited for the edge to log something
# would wait out its whole limit and then find the evidence only after giving
# up. Written to its own file, and rewritten rather than appended: this is
# polled once a second, and `pm logs` returns the entire log every time.
collect_edge_log() {
  if [[ ${PROVISION} == "external" ]]; then
    cp -f "${OUT}/logs/css-edge.log" "${OUT}/logs/css-edge-live.log" 2>/dev/null || true
  else
    pm logs "${C_EDGE}" >"${OUT}/logs/css-edge-live.log" 2>&1 || true
  fi
}

edge_logged() {
  local needle="$1"
  collect_edge_log
  grep -q -- "${needle}" "${OUT}/logs/css-edge-live.log" 2>/dev/null
}

# Is the edge listening on the local request topics yet?
#
# The edge connects to the local broker, syncs from the server, and only then
# subscribes -- and a broker keeps nothing for a subscriber that is not there
# yet. So a stage that publishes as soon as the syncs are logged can lose its
# first messages outright: on CI (2026-12-05) the conditions stage's two alive
# pulses went out 120 ms before the subscription, the edge never heard the
# plug, and every lease after was refused ModuleOffline. Wait for this before
# the first publish a stage needs the edge to hear.
edge_listening() {
  edge_logged "Subscribed to local resource request topics"
}

# lease_seen <needle>... -- did the edge publish, within one second, a lease
# carrying every needle?
#
# For waiting until the edge has ACTED on a message rather than merely been
# sent it. A pulse is credited by the edge's MQTT loop and leases are issued
# by its own timer, so a lease can go out after the pulse was published and
# before it was read: the lease stage's window 1b once opened on a tick 40 ms
# after plug2's pulse that still called plug2 offline. Leases go out twice a
# second while an edge runs, so a one-second sample always holds some.
lease_seen() {
  local sample="${STACK_DIR}/lease-seen.txt"
  mqtt_sub "resource/lease" 1 "${sample}"
  awk 'BEGIN { n = ARGC; for (i = 1; i < n; i++) { need[i] = ARGV[i]; delete ARGV[i] }; k = n - 1 }
    { for (i = 1; i <= k; i++) if (index($0, need[i]) == 0) next; found = 1; exit }
    END { exit !found }' "$@" <"${sample}"
}

collect_stack_logs() {
  collect_server_log
  if [[ ${PROVISION} != "external" ]]; then
    pm logs "${C_PG}" >"${OUT}/logs/postgres.log" 2>&1 || true
    pm logs "${C_MQTT}" >"${OUT}/logs/mosquitto.log" 2>&1 || true
  fi
}

# Run a one-shot binary from e2e/artifacts and echo everything it printed.
#
# Same provisioning split as start_edge: on the host it runs directly, under
# containers it runs in the server image with the artifacts mounted. Output is
# returned rather than logged, because the caller asserts on what it says --
# a one-shot that did nothing at all also exits zero.
run_artifact() {
  local binary="$1"
  shift
  if [[ ${PROVISION} == "external" ]]; then
    "${ROOT}/e2e/artifacts/${binary}" "$@" 2>&1
  else
    pm run --rm --network host \
      -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
      "${IMG_SERVER_LOCAL}" "/artifacts/${binary}" "$@" 2>&1
  fi
}

# ---------------------------------------------------------------------------
# Node drivers
# ---------------------------------------------------------------------------
# Stages needing request bodies, JSON and concurrency run a .mjs driver rather
# than more shell. The driver runs in the pinned Node image under
# podman/docker -- with --network host, so 127.0.0.1 still means the stack --
# and on the host under external, where CI has already installed Node for the
# frontend jobs.
#
# The whole e2e/ tree is mounted, not just e2e/drivers: the drivers read
# ../corpus/hostile.json and ../corpus/endpoints.json, and mounting only the
# scripts made the fuzz stage die on ENOENT before its first assertion.
#
# The driver's contract, in both environments: it writes a TSV of
# `name<TAB>status<TAB>message` to $CASES_OUT and exits non-zero if any case
# failed. Nothing parses its stdout, so a driver is free to log.
#
# Node discovery for the host-run helpers below.
#
# e2e/build.sh bootstraps a checksum-pinned Node into $REAPER_CACHE_NODE (or
# e2e/.node) so a toolchain exists where the environment supplies none. An
# already-present `node` wins, which keeps CI on the one its own setup step
# installed. Note the reaper caveat: that bootstrap runs inside the build
# container, so on a guest its node is not on the host -- see run_reader_node.
# The directory holding a bootstrapped node binary, or empty. No die: a caller
# decides what a missing host node means -- ensure_node treats it as fatal,
# run_reader_node falls back to a container.
bootstrapped_node_dir() {
  local n
  n="$(find "${REAPER_CACHE_NODE:-${ROOT}/e2e/.node}" -maxdepth 3 -type f -name node -perm -u+x 2>/dev/null | head -1)"
  [[ -n ${n} ]] && dirname "${n}"
}

ensure_node() {
  command -v node >/dev/null 2>&1 && return 0
  local dir
  dir="$(bootstrapped_node_dir)"
  [[ -n ${dir} ]] \
    || die "no node on PATH and none bootstrapped by e2e/build.sh"
  PATH="${dir}:${PATH}"
  export PATH
}

# Run the Tier 11 evidence reader over a transcript, printing the rendered
# document to stdout.
#
# Prefers a node on the host -- the reader's point is running with no engine and
# no stack, which is where somebody sits down to read evidence (the FreeBSD
# workstation, a laptop). But `exec = "host"` on a reaper guest has no host
# node: build.sh bootstraps one, yet build runs inside a container
# (exec = "container"), so its node lands in that container's cache and never on
# the guest host -- `find /` on the guest turns up no node at all. Every other
# driver sidesteps this by running node in the pinned image via run_node; the
# reader was the one host-node user, and it is why the evidence stage aborted the
# whole run on a guest even though every tier passed.
#
# So: host node if there is one; otherwise the same image run_node uses, with
# e2e read-only and the stack dir (which holds the transcript) mounted at
# /stack. `--provision=external` means the caller owns the engine and images, so
# there is nothing to fall back to -- return non-zero and let the stage record a
# graceful failure rather than die mid-run.
run_reader_node() { # run_reader_node <transcript-path-under-stack-dir>
  local src="$1"
  if command -v node >/dev/null 2>&1 || [[ -n "$(bootstrapped_node_dir)" ]]; then
    ensure_node
    node "${ROOT}/e2e/evidence/transcript.mjs" "${src}"
  elif [[ ${PROVISION} != "external" ]]; then
    pm run --rm \
      -v "${ROOT}/e2e:/e2e:ro" \
      -v "${STACK_DIR}:/stack" \
      "${IMG_NODE}" node "/e2e/evidence/transcript.mjs" "/stack/$(basename "${src}")"
  else
    return 1
  fi
}

run_node() {
  local script="$1"
  shift
  local cases_out="${STACK_DIR}/driver-cases.tsv"
  : >"${cases_out}"

  if [[ ${PROVISION} == "external" ]]; then
    # e2e/build.sh bootstraps a checksum-pinned Node into $REAPER_CACHE_NODE (or
    # e2e/.node), so the drivers have a toolchain even where the environment
    # supplies none. An already-present `node` wins, which keeps CI on the one
    # its own setup step installed.
    ensure_node
    CASES_OUT="${cases_out}" \
      CSS_BASE_URL="http://127.0.0.1:${SERVER_PORT}" \
      CSS_METRICS_URL="http://127.0.0.1:${METRICS_PORT}" \
      CSS_STACK_DIR="${STACK_DIR}" \
      CSS_DB_ENCODING="${PG_ENCODING}" \
      CSS_GROUPSIO_SINK_URL="http://127.0.0.1:${GROUPSIO_PORT}" \
      CSS_STRIPE_SINK_URL="http://127.0.0.1:${STRIPE_PORT}" \
      CSS_BAM_SINK_PORT="${BAM_PORT}" \
      node "${ROOT}/e2e/drivers/${script}" "$@"
  else
    # Configuration the drivers read, forwarded explicitly.
    #
    # The host branch above gets these for free: it runs node in this shell, so
    # anything exported into the run reaches it. A container inherits nothing,
    # and every one of these silently took its default instead -- so under
    # podman the fuzzer always ran 400 iterations however it was configured, the
    # concurrency tier always used its default rounds and fanout, and
    # CSS_FUZZ_SEED did nothing at all. SUMMARY.md printed a replay command
    # built around that seed, which could not have worked.
    #
    # Forwarded only when set, rather than as `-e VAR=${VAR:-}`: an empty value
    # is not the same as an absent one. `Number(process.env.CSS_FUZZ_ITERATIONS
    # ?? 400)` reads an empty string as 0, so passing a blank would run the
    # fuzzer zero times and report success.
    local -a passthrough=()
    local v
    for v in CSS_FUZZ_ITERATIONS CSS_FUZZ_SEED CSS_FUZZ_BATCH \
      CSS_RACE_ROUNDS CSS_RACE_FANOUT CSS_RUN_TAG \
      CSS_JOURNEY_ITERATIONS CSS_JOURNEY_SEED CSS_JOURNEY_CHECK_EVERY \
      REAPER_CONTROL; do
      [[ -n ${!v:-} ]] && passthrough+=(-e "${v}=${!v}")
    done

    pm run --rm --network host \
      ${passthrough[@]+"${passthrough[@]}"} \
      -e CASES_OUT=/stack/driver-cases.tsv \
      -e CSS_BASE_URL="http://127.0.0.1:${SERVER_PORT}" \
      -e CSS_METRICS_URL="http://127.0.0.1:${METRICS_PORT}" \
      -e CSS_STACK_DIR=/stack \
      -e CSS_DB_ENCODING="${PG_ENCODING}" \
      -e CSS_GROUPSIO_SINK_URL="http://127.0.0.1:${GROUPSIO_PORT}" \
      -e CSS_STRIPE_SINK_URL="http://127.0.0.1:${STRIPE_PORT}" \
      -e CSS_BAM_SINK_PORT="${BAM_PORT}" \
      -v "${ROOT}/e2e:/e2e:ro" \
      -v "${STACK_DIR}:/stack" \
      "${IMG_NODE}" node "/e2e/drivers/${script}" "$@"
  fi
}

# Fold a driver's TSV into this stage's cases. Separated from run_node so a
# driver that exits non-zero still has its individual results recorded --
# "the driver failed" is not a useful test report.
absorb_driver_cases() {
  local cases_out="${STACK_DIR}/driver-cases.tsv"
  local n=0
  if [[ ! -s ${cases_out} ]]; then
    record_case "driver/produced-results" fail \
      "the driver wrote no cases; its own output is in the stage log"
    return 1
  fi
  while IFS=$'\t' read -r name status message; do
    [[ -z ${name} ]] && continue
    record_case "${name}" "${status}" "${message}"
    n=$((n + 1))
  done <"${cases_out}"
  log "  absorbed ${n} case(s) from the driver"
  return 0
}

# ---------------------------------------------------------------------------
# css-edge
# ---------------------------------------------------------------------------
# Started the same two ways css-server is, for the same reason: under
# podman/docker in the bookworm runtime image, and as a host process under
# --provision=external.
#
# `start_edge <binary> <frontend-path>` -- the binary is a name under
# e2e/artifacts, so the caller chooses between `css-edge` (release, which
# embeds its bundle) and `css-edge-dbg` (debug, which serves the path).
C_EDGE="css-e2e-edge"

# `start_edge <binary> <frontend-path> [config-basename]`.
#
# The config is a parameter rather than a fixed name so two stages can run an
# edge in one battery without writing over each other's configuration -- the
# devices stage runs an Unauthenticated one, the lease stage a registered one,
# and silently sharing a file would make whichever ran second depend on the
# order they happened to be listed in.
# Under --provision=external every process of a kind appends to one log for
# the whole run, and `*_logged` greps that log to wait for a line. So a wait
# for "Module state synced" on the SECOND edge of a run returned on the
# FIRST edge's line, before this edge had any wiring, and an alive pulse sent
# on the strength of it marked no module -- CI refused every lease in the
# conditions stage as ModuleOffline while the podman axis, whose `pm logs` is
# per container, passed. The live log is now this process's alone: what was
# there before moves to <name>.history.log, so nothing is lost and nothing
# earlier can satisfy a wait.
rotate_log() {
  local live="${OUT}/logs/$1.log"
  if [[ -s ${live} ]]; then
    cat "${live}" >>"${OUT}/logs/$1.history.log"
    : >"${live}"
  fi
}

start_edge() {
  local binary="$1" frontend="$2" config="${3:-edge.config.toml}"
  if [[ ${PROVISION} == "external" ]]; then
    rotate_log css-edge
    RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
      TZ="${STACK_TZ}" \
      "${ROOT}/e2e/artifacts/${binary}" \
      --config "${STACK_DIR}/${config}" \
      --frontend-path "${frontend}" \
      >>"${OUT}/logs/css-edge.log" 2>&1 &
    echo $! >"${STACK_DIR}/edge.pid"
    return 0
  fi

  pm run -d --name "${C_EDGE}" --network host \
    -e RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
    -e TZ="${STACK_TZ}" \
    -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
    -v "${STACK_DIR}:/stack" \
    "${IMG_SERVER_LOCAL}" "/artifacts/${binary}" \
    --config "/stack/${config}" \
    --frontend-path "/stack/${frontend##*/}" \
    >/dev/null
}

# ── the IoT bridge ───────────────────────────────────────────────────────────
# Started and stopped the way css-edge is, from the same /artifacts mount and
# the same runtime image, so it is linked against the glibc it runs on. Its CLI
# differs (`--config <file> run`), which is the only reason it is not start_edge.
C_BRIDGE="css-e2e-bridge"

start_bridge() {
  local config="${1:-bridge.config.toml}"
  if [[ ${PROVISION} == "external" ]]; then
    rotate_log spaces-iot-bridge
    RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
      "${ROOT}/e2e/artifacts/spaces-iot-bridge" \
      --config "${STACK_DIR}/${config}" run \
      >>"${OUT}/logs/spaces-iot-bridge.log" 2>&1 &
    echo $! >"${STACK_DIR}/bridge.pid"
    return 0
  fi
  pm run -d --name "${C_BRIDGE}" --network host \
    -e RUST_LOG="${CSS_E2E_RUST_LOG:-info}" \
    -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
    -v "${STACK_DIR}:/stack" \
    "${IMG_SERVER_LOCAL}" "/artifacts/spaces-iot-bridge" \
    --config "/stack/${config}" run \
    >/dev/null
}

# One-shot: claim an invite and write the identity file under /stack. Runs the
# bridge's own `register`, so the stage tests the real path and not a stand-in.
register_bridge() {
  local device="$1" invite="$2" config="${3:-bridge.config.toml}"
  if [[ ${PROVISION} == "external" ]]; then
    "${ROOT}/e2e/artifacts/spaces-iot-bridge" --config "${STACK_DIR}/${config}" \
      register --device "${device}" --invite "${invite}" \
      >>"${OUT}/logs/spaces-iot-bridge-register.log" 2>&1
    return $?
  fi
  pm run --rm --network host \
    -v "${ROOT}/e2e/artifacts:/artifacts:ro" \
    -v "${STACK_DIR}:/stack" \
    "${IMG_SERVER_LOCAL}" "/artifacts/spaces-iot-bridge" --config "/stack/${config}" \
    register --device "${device}" --invite "${invite}" \
    >>"${OUT}/logs/spaces-iot-bridge-register.log" 2>&1
}

collect_bridge_log() {
  if [[ ${PROVISION} == "external" ]]; then
    cp -f "${OUT}/logs/spaces-iot-bridge.log" "${OUT}/logs/spaces-iot-bridge-live.log" 2>/dev/null || true
  else
    pm logs "${C_BRIDGE}" >"${OUT}/logs/spaces-iot-bridge-live.log" 2>&1 || true
  fi
}

bridge_logged() {
  local needle="$1"
  collect_bridge_log
  grep -q -- "${needle}" "${OUT}/logs/spaces-iot-bridge-live.log" 2>/dev/null
}

# ── the fake Home Assistant (bridge #20) ─────────────────────────────────────
# A Node script with no dependencies (e2e/drivers/fake-ha.mjs), run the way
# the drivers are: from the same Node image under podman, from the host's
# node otherwise. It listens on the loopback, which --network host shares.
C_FAKE_HA="css-e2e-fake-ha"
FAKE_HA_PORT=18123

start_fake_ha() {
  # Arguments: entity=initial-state pairs.
  if [[ ${PROVISION} == "external" ]]; then
    rotate_log fake-ha
    ensure_node
    CSS_STACK_DIR="${STACK_DIR}" \
      node "${ROOT}/e2e/drivers/fake-ha.mjs" "${FAKE_HA_PORT}" "$@" \
      >>"${OUT}/logs/fake-ha.log" 2>&1 &
    echo $! >"${STACK_DIR}/fake-ha.pid"
    return 0
  fi
  pm run -d --name "${C_FAKE_HA}" --network host \
    -e CSS_STACK_DIR=/stack \
    -v "${ROOT}/e2e:/e2e:ro" \
    -v "${STACK_DIR}:/stack" \
    "${IMG_NODE}" node /e2e/drivers/fake-ha.mjs "${FAKE_HA_PORT}" "$@" \
    >/dev/null
}

fake_ha_logged() {
  local needle="$1"
  if [[ ${PROVISION} != "external" ]]; then
    pm logs "${C_FAKE_HA}" >"${OUT}/logs/fake-ha.log" 2>&1 || true
  fi
  grep -q -- "${needle}" "${OUT}/logs/fake-ha.log" 2>/dev/null
}

# ha_called <entity> <service> <count> -- true once the fake Home Assistant
# has recorded at least <count> calls of <service> on <entity> (a pacing
# check; the driver judges the calls themselves).
ha_called() {
  local n
  n="$(grep -F "\"entity_id\":\"$1\"" "${STACK_DIR}/fake-ha-calls.jsonl" 2>/dev/null \
    | grep -cF "\"service\":\"$2\"" || true)"
  [[ ${n:-0} -ge $3 ]]
}

stop_fake_ha() {
  if [[ ${PROVISION} == "external" ]]; then
    if [[ -f "${STACK_DIR}/fake-ha.pid" ]]; then
      kill "$(cat "${STACK_DIR}/fake-ha.pid")" 2>/dev/null || true
      rm -f "${STACK_DIR}/fake-ha.pid"
    fi
  else
    pm logs "${C_FAKE_HA}" >"${OUT}/logs/fake-ha.log" 2>&1 || true
    pm rm -f "${C_FAKE_HA}" >/dev/null 2>&1 || true
  fi
}

stop_bridge() {
  if [[ ${PROVISION} == "external" ]]; then
    if [[ -f "${STACK_DIR}/bridge.pid" ]]; then
      kill "$(cat "${STACK_DIR}/bridge.pid")" 2>/dev/null || true
      rm -f "${STACK_DIR}/bridge.pid"
    fi
  else
    pm logs "${C_BRIDGE}" >>"${OUT}/logs/spaces-iot-bridge.log" 2>&1 || true
    pm rm -f "${C_BRIDGE}" >/dev/null 2>&1 || true
  fi
}

stop_edge() {
  if [[ ${PROVISION} == "external" ]]; then
    if [[ -f "${STACK_DIR}/edge.pid" ]]; then
      kill "$(cat "${STACK_DIR}/edge.pid")" 2>/dev/null || true
      rm -f "${STACK_DIR}/edge.pid"
    fi
  else
    pm logs "${C_EDGE}" >>"${OUT}/logs/css-edge.log" 2>&1 || true
    pm rm -f "${C_EDGE}" >/dev/null 2>&1 || true
  fi
  # The port has to actually be free before the next binary is started, or the
  # second half of the devices stage asserts against the first half's process.
  local waited=0
  while tcp_open 8080 && [[ ${waited} -lt 15 ]]; do
    sleep 1
    waited=$((waited + 1))
  done
}
