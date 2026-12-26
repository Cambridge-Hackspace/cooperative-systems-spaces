#!/usr/bin/env bash
#
# The stack battery: tiers 6-11 of docs/testing-methodology.md.
#
# Provisioning-agnostic on purpose. reaper is the pre-push loop, but GitHub CI
# is the gate and must be able to run this without reaper existing, so the
# Postgres and MQTT endpoints come from the environment and are only started
# here when --provision says to:
#
#   --provision=podman     start the stack with podman   (the reaper path)
#   --provision=docker     start the stack with docker   (the CI-with-DinD path)
#   --provision=external   no container engine. Postgres is the caller's, named by
#                          CSS_TEST_DATABASE_URL; the MQTT broker is started here as
#                          a host process, because a service container cannot be
#                          pointed at a mosquitto config. CSS_TEST_MQTT_URL is NOT
#                          read by anything -- it was named here and never
#                          implemented, which is how CI ran with no broker at all.
#
# Pipes are safe in this file because of `set -Eeuo pipefail` below. They are
# NOT safe in .reaper.toml's run.cmd, which is handed to dash -- see e2e/lib.sh.
set -Eeuo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${HERE}/.." && pwd)"
cd "${ROOT}"

# shellcheck source=e2e/lib.sh
source "${HERE}/lib.sh"
# shellcheck source=e2e/images.env
source "${HERE}/images.env"
# shellcheck source=e2e/stack.sh
source "${HERE}/stack.sh"

OUT="${REAPER_OUT:-${HERE}/out}"
mkdir -p "${OUT}/junit" "${OUT}/logs"

# ---------------------------------------------------------------------------
# Stages
# ---------------------------------------------------------------------------
# Only stages that are actually implemented appear here. A stage listed but
# unimplemented would either fail every run or, worse, pass without doing
# anything -- and a suite that reports green for work it did not do is the
# specific failure this whole exercise exists to prevent.
#
# STAGES_ALL grows as tiers land. TESTING.md tracks what each one covers.
# devseed is in the battery rather than beside it, and it runs LATE -- after
# every assertion tier, before `logs` so its own noise is still inspected.
#
# Late because of one line in contract.mjs:
#
#     const admin = await account('admin', { email: ADMIN_EMAIL })
#     assertEq('contract/initial-setup-grants-admin', 'admin', admin.user?.role)
#
# `[initial_setup]` grants admin to the *first* registration at one configured
# address. That is a once-per-database event, and the contract tier exists to
# assert on it. A fixture that claims the address first does not merely
# inconvenience the drivers -- it consumes the event, and the tier can never
# prove the property again. Ordering devseed after contract leaves the one-shot
# where it belongs; devseed then adopts the admin that already exists rather
# than competing for it.
#
# In the battery at all because a stage nothing runs is a stage that rots. This
# one asserted the pre-#77 role name `"Admin"` and went on failing for weeks
# after the taxonomy migration renamed the roles, because `reaper test` never
# executed it and nobody brought devlive up in the meantime. It costs about two
# seconds against a nine-minute gate, and in exchange the firmware fixture it
# seeds -- tool-on and tool-off against a seeded card, per FIRMWARE.md -- is
# proved on every commit instead of whenever somebody happens to look.
#
# `pages` sits AFTER `contract`, which looks arbitrary and is not. There is one
# address that grants admin, so only the first driver to REGISTER it observes
# the grant -- which is `contract/initial-setup-grants-admin`, and `account()`
# throws rather than adopting, by design. `pages` needs an administrator now
# that it drives the refresh endpoint (#157), and a driver that needs one has to
# run after the stage that asserts how one is minted. It used to run fourth,
# where it claimed nothing; moving it is cheaper than giving the pages tier a
# second stage, and three stages later is still early enough to fail fast on a
# wiki fixture that did not build.
#
# `toolpass` stays where #38 put it, beside `schema`: it needs Postgres and not
# the server, it drives its own scratch database, and it opens no HTTP session at
# all -- so it claims no address and nothing in it cares where the admin comes
# from.
STAGES_ALL="preflight,up,schema,toolpass,calendar,restart,contract,pages,roles,mfa,cookie,mail,emails,groupsio,stripe,toolbilling,cards,merge,alerts,waivers,circuits,doors,resources,oidc,notify,visitors,toolmodules,bypass,lease,bridge,conditions,mqttloss,fuzz,concurrency,journeys,cmi5,health,devices,browser,audit,evidence,devseed,logs,down"
STAGES_DEFAULT="preflight,up,schema,toolpass,calendar,restart,contract,pages,roles,mfa,cookie,mail,emails,groupsio,stripe,toolbilling,cards,merge,alerts,waivers,circuits,doors,resources,oidc,notify,visitors,toolmodules,bypass,lease,bridge,conditions,mqttloss,fuzz,concurrency,journeys,cmi5,health,devices,browser,audit,evidence,devseed,logs,down"
# Everything a stage name is allowed to be. Both validation sites read this.
STAGES_VALID="${STAGES_ALL}"

PROVISION="podman"
ENGINE=""
STAGES="${STAGES_DEFAULT}"

usage() {
  cat <<'EOF'
usage: e2e/run.sh [options]

  --only <a,b,c>     run exactly these stages (or "all", or "default")
  --skip <a,b>       run the default set minus these
  --provision <how>  podman | docker | external   (default: podman)
  --engine <name>    override the container engine binary
  --list-stages      print every implemented stage and exit
  -h, --help         this
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --only)
      STAGES="$2"
      shift 2
      ;;
    --only=*)
      STAGES="${1#*=}"
      shift
      ;;
    --skip)
      STAGES="$(printf '%s' "${STAGES_DEFAULT}" | tr ',' '\n' \
        | grep -vxF -e "${2//,/$'\n'}" | paste -sd, -)"
      shift 2
      ;;
    --provision)
      PROVISION="$2"
      shift 2
      ;;
    --provision=*)
      PROVISION="${1#*=}"
      shift
      ;;
    --engine)
      ENGINE="$2"
      shift 2
      ;;
    --engine=*)
      ENGINE="${1#*=}"
      shift
      ;;
    --list-stages)
      printf '%s\n' "${STAGES_VALID//,/$'\n'}"
      exit 0
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) die "unknown argument: $1 (try --help)" ;;
  esac
done

[[ ${STAGES} == "all" ]] && STAGES="${STAGES_ALL}"
[[ ${STAGES} == "default" ]] && STAGES="${STAGES_DEFAULT}"

# Every stage named has to exist, and the check belongs here rather than at
# dispatch. Stages are dispatched as `"stage_${stage}"`, so a name with no
# function behind it becomes a command-not-found that is recorded as though the
# stage ran and failed -- which reads as a broken tier rather than as a typo.
#
# `.reaper.toml`'s [profiles.hunt] named `journeys`, a stage that does not
# exist, and would have reported exactly that.
for _stage in ${STAGES//,/ }; do
  case ",${STAGES_VALID}," in
    *",${_stage},"*) ;;
    *) die "no such stage: ${_stage}. Valid: ${STAGES_VALID}" ;;
  esac
done
unset _stage

case "${PROVISION}" in
  podman) ENGINE="${ENGINE:-podman}" ;;
  docker) ENGINE="${ENGINE:-docker}" ;;
  external) ENGINE="${ENGINE:-}" ;;
  *) die "--provision must be podman, docker or external (got '${PROVISION}')" ;;
esac

has_stage() { [[ ",${STAGES}," == *",$1,"* ]]; }

# Every named stage must exist. A typo that silently ran nothing would be
# indistinguishable from a pass.
for want in ${STAGES//,/ }; do
  [[ ",${STAGES_VALID}," == *",${want},"* ]] \
    || die "no such stage: '${want}'. Implemented: ${STAGES_VALID}"
done

FAILED_STAGES=""

# ===========================================================================
# preflight -- assert this suite's own preconditions rather than discovering
# them three stages later as something that reads like a product bug.
# ===========================================================================
stage_preflight() {
  cases_begin preflight

  # --- the tools this suite assumes ---------------------------------------
  # Named explicitly so that the next template gap fails in one line with the
  # missing tool's name, rather than deep inside a stage. Note what is NOT
  # here: no jq, no python3, no unzip, and no git. Everything below is a shell
  # builtin, coreutils, or the engine.
  #
  # `git` is deliberately absent. The ubuntu-26.04 template carries
  # ZFS, podman, rsync and a guest agent -- no git -- and the run verb executes
  # on the host rather than in the toolchain image. preflight found that on the
  # first real run, which is what it is for.
  local t
  # `openssl` joined this list with the SMTP sink's STARTTLS support: stack.sh
  # generates the sink a certificate per run, and without one the `up` stage
  # dies with a message about a certificate rather than about a missing tool.
  for t in sed grep awk tr sort comm install find openssl; do
    if command -v "${t}" >/dev/null 2>&1; then
      record_case "tool/${t}" ok
    else
      record_case "tool/${t}" fail "not on PATH"
    fi
  done

  # --- the container engine ------------------------------------------------
  if [[ ${PROVISION} == "external" ]]; then
    record_case "engine" skip "--provision=external: the caller supplies the stack"
    if [[ -n ${CSS_TEST_DATABASE_URL:-} ]]; then
      record_case "env/CSS_TEST_DATABASE_URL" ok
    else
      record_case "env/CSS_TEST_DATABASE_URL" fail \
        "--provision=external requires it; there is nothing to connect to"
    fi

    # The broker is this suite's to start even here, so the binary has to be
    # present. Asserted at preflight rather than left to start_mosquitto,
    # because a missing broker does not degrade the run: css-server refuses to
    # boot without one, so the symptom is a 120-second timeout in `up` and
    # fifteen connection-refused cases across six later stages, none of which
    # says the word "mosquitto" anywhere.
    if command -v mosquitto >/dev/null 2>&1; then
      record_case "tool/mosquitto" ok
    else
      record_case "tool/mosquitto" fail \
        "--provision=external starts the broker itself: apt-get install -y mosquitto"
    fi

    # A separate package from the broker, and separately missing: the mqttloss
    # stage publishes with it. Asserted here for the same reason as the broker
    # above -- without it the first thing anybody sees is
    # "mqtt_pub failed with the broker up" in a stage about broker outages,
    # which reads as the server having broken rather than as a tool this suite
    # needs not being installed. Under container provisioning the publish runs
    # inside the broker's own image, so this is an external-only requirement.
    if command -v mosquitto_pub >/dev/null 2>&1; then
      record_case "tool/mosquitto_pub" ok
    else
      record_case "tool/mosquitto_pub" fail \
        "--provision=external publishes from the host: apt-get install -y mosquitto-clients"
    fi
  else
    if command -v "${ENGINE}" >/dev/null 2>&1; then
      record_case "engine/${ENGINE}" ok
      # "Installed" and "able to start a container" are different claims. An
      # engine missing the packet-filter tooling its network backend drives
      # installs cleanly, reports healthy, pulls images, and fails only when
      # something tries to run.
      if pm run --rm "${IMG_RUNTIME}" true >/dev/null 2>&1; then
        record_case "engine/can-run-a-container" ok
      else
        record_case "engine/can-run-a-container" fail \
          "${ENGINE} is installed but could not start a container"
      fi
    else
      record_case "engine/${ENGINE}" fail "not on PATH"
    fi
  fi

  # --- build artifacts match this working tree -----------------------------
  # Without this, a run that skipped the build silently tests yesterday's
  # binaries and reports on code that is not in the tree.
  if [[ -f e2e/artifacts/BUILD.txt ]]; then
    record_case "artifacts/present" ok

    # Staleness, checked without git.
    #
    # The risk is running the suite against binaries built from different code
    # -- a `reaper run` after an edit but without a `reaper build`. The obvious
    # check is `git rev-parse HEAD` against the commit build.sh recorded, and
    # that is what this used to do; it failed on the first real session run
    # because the guest has no git, and BUILD.txt's commit came from the
    # toolchain container, which does. Comparing against a value that is
    # always "unknown" on one side is a check that always fails, which is only
    # marginally better than one that always passes.
    #
    # Modification time answers the same question with tools that are actually
    # present: if any source file is newer than the artifacts, the artifacts
    # are stale, whatever commit they claim.
    local newer
    newer="$(find server/src cli/src edge/src css_lib/src checks/src \
      Cargo.toml Cargo.lock -newer e2e/artifacts/BUILD.txt 2>/dev/null | head -5)"
    if [[ -z ${newer} ]]; then
      record_case "artifacts/not-stale" ok
    else
      record_case "artifacts/not-stale" fail \
        "source is newer than BUILD.txt; run e2e/build.sh. First: ${newer//$'\n'/, }"
    fi

    # And when git *is* available -- the workstation, and CI -- take the
    # stronger reading too.
    if command -v git >/dev/null 2>&1 && git rev-parse HEAD >/dev/null 2>&1; then
      local built_commit head_commit
      built_commit="$(awk '/^commit:/ {print $2}' e2e/artifacts/BUILD.txt)"
      head_commit="$(git rev-parse HEAD)"
      assert_eq "artifacts/commit-matches-tree" "${head_commit}" "${built_commit}"
    else
      record_case "artifacts/commit-matches-tree" skip "no git here; the modification-time check above is what covers staleness"
    fi
  else
    record_case "artifacts/present" fail \
      "e2e/artifacts/BUILD.txt missing -- run e2e/build.sh first"
  fi

  # --- image digests agree with the manifest -------------------------------
  # reaper pre-pulls what .reaper.toml names; run.sh pulls what images.env
  # names. If they drift, the pre-pull silently stops helping -- or the run
  # uses bytes the manifest does not claim. The duplication is the check.
  # Only the `[run] images` block, not every digest in the file. `build.image`
  # is reaper's toolchain for the build verb; run.sh never pulls it and it has
  # no business in images.env. This narrowing covers exactly that one key --
  # every digest that run.sh could actually use is still compared.
  local manifest_digests env_digests
  manifest_digests="$(sed -n '/^images = \[/,/^]/p' .reaper.toml \
    | grep -oE '@sha256:[0-9a-f]{64}' | sort -u)"
  env_digests="$(grep -oE '@sha256:[0-9a-f]{64}' e2e/images.env | sort -u)"

  if [[ -z ${manifest_digests} ]]; then
    record_case "images/manifest-parsed" fail \
      "found no [run] images in .reaper.toml -- the comparison below would pass vacuously"
  else
    record_case "images/manifest-parsed" ok
  fi
  if [[ ${manifest_digests} == "${env_digests}" ]]; then
    record_case "images/digests-agree" ok
  else
    record_case "images/digests-agree" fail \
      "$(printf '%s' "$(comm -3 <(printf '%s\n' "${manifest_digests}") \
        <(printf '%s\n' "${env_digests}") | tr '\n' ' ')")"
  fi

  # --- disk ---------------------------------------------------------------
  # The Ubuntu guest's boot disk has under 4 GiB free and this suite pulls
  # ~3.5 GiB of images. Naming the number means a future failure says "disk"
  # rather than something that reads like a registry fault.
  local avail_kb floor_kb
  avail_kb="$(df -Pk . | awk 'NR==2 {print $4}')"
  floor_kb=$((8 * 1024 * 1024))
  if [[ ${avail_kb} -ge ${floor_kb} ]]; then
    record_case "disk/free-above-8GiB" ok
  else
    record_case "disk/free-above-8GiB" fail \
      "$((avail_kb / 1024)) MiB free at $(pwd); this suite needs 8 GiB"
  fi

  # The stack script's own self-test (#187): a stale sink is replaced, a
  # foreign listener is refused, a clean start is a clean start.
  if bash "${HERE}/test/smtp-sink.sh" >"${OUT}/logs/smtp-sink-selftest.log" 2>&1; then
    record_case "stack/smtp-sink-self-test" ok
  else
    record_case "stack/smtp-sink-self-test" fail "see logs/smtp-sink-selftest.log"
  fi

  emit_junit preflight "provision=${PROVISION}" "engine=${ENGINE:-none}"
}

# ===========================================================================
# up -- the stack, brought up in the order the code requires
# ===========================================================================
# The order is not a preference. `MqttService::new` calls `connect().wait()?`
# and `main.rs` propagates the error, so with `edge_enabled` the server will not
# boot at all if the broker is down -- and the resulting message reads like a
# configuration fault rather than an ordering one. Postgres first because the
# server connects to it during the same boot, mosquitto second, server last.
stage_up() {
  cases_begin up
  stack_paths

  if [[ ${PROVISION} == "external" ]]; then
    # CI supplies the services. What it cannot supply is the assurance that
    # they are the ones this suite expects, so the checks below still run --
    # against whatever is there.
    record_case "up/provisioned-externally" skip \
      "the caller supplied postgres; the broker is started below, here"
    [[ -n ${CSS_TEST_DATABASE_URL:-} ]] \
      || {
        record_case "up/database-url" fail "CSS_TEST_DATABASE_URL is unset"
        emit_junit up
        return 1
      }
    parse_external_database_url "${CSS_TEST_DATABASE_URL}"
    record_case "up/database-url" ok
  else
    stack_rm_quiet
    start_postgres
    if wait_for "postgres" 90 pg_ready; then
      record_case "up/postgres" ok
    else
      record_case "up/postgres" fail "never became ready; see logs/postgres.log"
      collect_stack_logs
      emit_junit up
      return 1
    fi

  fi

  # The broker, and it is started in BOTH provisioning modes.
  #
  # This block lived inside the `else` above until CI ran for the first time,
  # so --provision=external started no broker at all -- while `up` recorded
  # "the caller supplied postgres and mqtt", a claim nothing checked. A missing
  # broker is not a degraded stack, it is no stack: MqttService::new connects
  # during boot and main.rs propagates the failure, so css-server exits before
  # it binds. The suite then waited 120 seconds for a process that was already
  # gone, and six stages produced fifteen "connection refused" cases against a
  # port nothing was ever going to listen on.
  #
  # `start_mosquitto` always had the host-process path this needs; only the call
  # site was missing. "External" means no container engine, not no services:
  # postgres arrives as a service container and the broker cannot, because
  # mosquitto 2 binds to loopback inside its own namespace and a GitHub service
  # container takes no command with which to point one at a config file.
  start_mosquitto
  if wait_for "mosquitto" 30 tcp_open "${MQTT_PORT}"; then
    record_case "up/mosquitto" ok
  else
    # Say why, not only that: the broker's own last words are the diagnosis
    # (an AppArmor-denied config read on Ubuntu 26.04 read here as a bare
    # timeout, and the reason sat unseen in an uploaded artifact).
    if [[ -s "${OUT}/logs/mosquitto.log" ]]; then
      warn "mosquitto's log ends:"
      tail -n 5 "${OUT}/logs/mosquitto.log" >&2
    fi
    record_case "up/mosquitto" fail "never accepted a connection on ${MQTT_PORT}"
    collect_stack_logs
    emit_junit up
    return 1
  fi

  # The snapshot is taken here -- after the cluster exists and *before*
  # css-server has connected once. Left to itself reaper snapshots after a
  # whole successful run, which would capture the migrated schema and every row
  # the suite created, and quietly retire the migration and bootstrap
  # assertions the schema and restart stages exist for.
  if [[ -n ${REAPER_CONTROL:-} && -x "${REAPER_CONTROL}/snapshot" ]]; then
    # REAPER_CONTROL is a directory of executables, not a socket. `snapshot`
    # keeps the first point it is given, so calling it on every run is the
    # intended use rather than something to guard against.
    if "${REAPER_CONTROL}/snapshot" >>"${OUT}/logs/reaper-control.log" 2>&1; then
      record_case "up/snapshot-before-migrations" ok
    else
      record_case "up/snapshot-before-migrations" fail \
        "the control channel refused the request; see logs/reaper-control.log"
    fi
  else
    record_case "up/snapshot-before-migrations" skip \
      "no REAPER_CONTROL; later runs replay against whatever state this one leaves"
  fi

  if [[ ${PROVISION} != "external" ]]; then
    if build_runtime_image; then
      record_case "up/runtime-image" ok
    else
      record_case "up/runtime-image" fail "see logs/runtime-image.log"
      emit_junit up
      return 1
    fi
  fi

  # The frontend bundle. The server's fallback is a ServeDir over it, and an
  # absent directory turns every non-API path into a 404 that looks like a
  # routing defect three stages later.
  if [[ -s "${ROOT}/frontend/dist/index.html" ]]; then
    record_case "up/frontend-bundle" ok
  else
    # A hard stop, not a recorded failure. Without the bundle the server's
    # bind mount does not resolve, the container never starts, and every stage
    # after this one reports a connection refused -- twenty failures all
    # describing one missing directory, with the actual cause four screens up.
    record_case "up/frontend-bundle" fail \
      "frontend/dist/index.html is missing or empty -- run e2e/build.sh"
    emit_junit up
    return 1
  fi

  # Before the server, because css-server's [email] points at it and a mailer
  # whose relay refuses the connection is indistinguishable, from the outside,
  # from a mailer that was never asked to send.
  # start_smtp_sink waits for the sink itself (#187): a port that answers is
  # not proof the sink this run started is the one answering.
  if start_smtp_sink; then
    record_case "up/smtp-sink" ok
  else
    record_case "up/smtp-sink" fail \
      "css-smtp-sink did not come up on ${SMTP_PORT} -- see the WARN above and logs/smtp-sink.log"
    collect_stack_logs
    emit_junit up
    return 1
  fi

  # The Groups.io destination for the groupsio stage. Started here with the other
  # sinks so it is up before the server, whose reconcile ticker will reach it.
  start_groupsio_sink
  if wait_for "css-groupsio-sink" 20 tcp_open "${GROUPSIO_PORT}"; then
    record_case "up/groupsio-sink" ok
  else
    record_case "up/groupsio-sink" fail "never accepted a connection on ${GROUPSIO_PORT}"
    collect_stack_logs
    emit_junit up
    return 1
  fi

  # The Stripe stand-in for the stripe stage. Started here with the other sinks
  # so it is up before the server, whose renewal ticker will reach it.
  start_stripe_sink
  if wait_for "css-stripe-sink" 20 tcp_open "${STRIPE_PORT}"; then
    record_case "up/stripe-sink" ok
  else
    record_case "up/stripe-sink" fail "never accepted a connection on ${STRIPE_PORT}"
    collect_stack_logs
    emit_junit up
    return 1
  fi

  write_stack_config
  record_case "up/config-written" ok

  start_server
  if wait_for "css-server" 120 server_ready; then
    record_case "up/css-server" ok
  else
    record_case "up/css-server" fail "never answered /status; see logs/css-server.log"
    collect_stack_logs
    emit_junit up
    return 1
  fi

  collect_stack_logs
  emit_junit up "encoding=${PG_ENCODING}" "tz=${STACK_TZ}" "provision=${PROVISION}"
}

pg_ready() {
  if [[ ${PROVISION} == "external" ]]; then
    tcp_open "${PG_PORT}"
  else
    pm exec "${C_PG}" pg_isready -h 127.0.0.1 -p "${PG_PORT}" -U "${PG_USER}"
  fi
}

server_ready() { [[ "$(http_status /status)" == "200" ]]; }

# postgresql://user:pass@host:port/db -- only the pieces sql_ro needs.
parse_external_database_url() {
  local url="${1#*://}"
  local creds="${url%%@*}" rest="${url#*@}"
  PG_USER="${creds%%:*}"
  PG_PASS="${creds#*:}"
  local hostport="${rest%%/*}"
  PG_PORT="${hostport##*:}"
  PG_DB="${rest#*/}"
  PG_DB="${PG_DB%%\?*}"
}

# ===========================================================================
# schema -- what the migrations actually built, on a hostile cluster
# ===========================================================================
stage_schema() {
  cases_begin schema
  stack_paths

  # --- the cluster is the hostile one we asked for -------------------------
  # Without this, every assertion below runs against whatever encoding the
  # image defaulted to, and the stage reports a pass for hostility it never
  # applied. Postgres has no migration path out of an encoding, so getting this
  # wrong is not recoverable within a run -- it has to fail here.
  assert_eq "schema/encoding" "${PG_ENCODING}" "$(sql_ro "SELECT pg_encoding_to_char(encoding) FROM pg_database WHERE datname = current_database()" | tr -d ' ')"
  assert_eq "schema/lc-collate" "C" "$(sql_ro "SELECT datcollate FROM pg_database WHERE datname = current_database()" | tr -d ' ')"
  assert_eq "schema/lc-ctype" "C" "$(sql_ro "SELECT datctype FROM pg_database WHERE datname = current_database()" | tr -d ' ')"

  # --- sql_ro is read-only, proven rather than asserted --------------------
  # The whole no-backdoors rule rests on this connection refusing writes. If
  # PGOPTIONS stopped being applied -- a psql version change, an engine that
  # drops -e, a typo -- every later stage could silently seed its own rows and
  # nothing would say so.
  if sql_ro "CREATE TABLE e2e_backdoor_probe (x int)" >/dev/null 2>&1; then
    record_case "schema/sql_ro-refuses-writes" fail \
      "the read-only connection accepted a CREATE TABLE; the no-backdoors rule is not in force"
  else
    record_case "schema/sql_ro-refuses-writes" ok
  fi

  # --- the migrations ran, all of them ------------------------------------
  local applied declared
  applied="$(sql_ro "SELECT count(*) FROM __diesel_schema_migrations" | tr -d ' ')"
  declared="$(find "${ROOT}/server/migrations" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')"
  assert_eq "schema/migrations-all-applied" "${declared}" "${applied}"
  if [[ ${declared} -lt 20 ]]; then
    record_case "schema/migrations-counted" fail \
      "only ${declared} migration directories found; the comparison above is vacuous"
  else
    record_case "schema/migrations-counted" ok
  fi

  # --- the tables the tiers below depend on exist -------------------------
  # Named individually rather than counted. A count tells you the number
  # changed; a name tells you which table went missing, and these are the ones
  # whose absence would make a later stage fail somewhere unrecognizable.
  local t
  # Names taken from server/src/schema.rs, not guessed. The first version of
  # this list asked for `toolguard_tools`, which has never existed -- ToolGuard
  # is a feature over `tools.external_id`, not a table -- so the stage reported
  # a missing table on every run and the report was the check's, not the
  # schema's.
  for t in users user_emails user_stripe_customers user_merges alert_acknowledgements alert_heartbeat_runs webhook_class_subscriptions resources doors access_rules device_bindings door_access_events door_checkins \
    schedules tools space_devices space_device_auth space_device_auth_requests \
    profile_config_versions webhooks audit_logs audit_event_types places \
    home_links oauth_clients oauth_signing_keys oauth_authorization_requests \
    oauth_authorization_codes oauth_refresh_tokens oauth_consents \
    notification_kinds notification_preferences notification_messages; do
    if [[ "$(sql_ro "SELECT to_regclass('public.${t}') IS NOT NULL" | tr -d ' ')" == "t" ]]; then
      record_case "schema/table/${t}" ok
    else
      record_case "schema/table/${t}" fail "not present after migration"
    fi
  done

  # --- the audit event-type lookup table is populated and enforcing --------
  # checks/tests/audit_event_types.rs proves the *migrations* say the right
  # thing; it reads SQL as text and never opens a database. These three prove
  # the database agrees, which is a different claim and the one that decides
  # whether an audit row is actually written.
  #
  # Every audit write is `let _ = create_audit_log(..)`. An empty lookup table
  # or a missing foreign key produces no error anywhere -- the first silently
  # rejects every audit row, the second silently accepts anything -- so neither
  # has a symptom that any other stage would notice.
  local registered fk_count check_count
  registered="$(sql_ro "SELECT count(*) FROM audit_event_types" | tr -d ' ')"
  if [[ ${registered} -ge 60 ]]; then
    record_case "schema/audit-event-types-seeded" ok
  else
    record_case "schema/audit-event-types-seeded" fail \
      "audit_event_types holds ${registered} rows; the seed did not run, and every \
audit write naming an unregistered type is being discarded in silence"
  fi

  fk_count="$(sql_ro "SELECT count(*) FROM pg_constraint \
    WHERE conrelid = 'public.audit_logs'::regclass AND contype = 'f' \
    AND confrelid = 'public.audit_event_types'::regclass" | tr -d ' ')"
  if [[ ${fk_count} -ge 1 ]]; then
    record_case "schema/audit-event-type-fk-present" ok
  else
    record_case "schema/audit-event-type-fk-present" fail \
      "audit_logs has no foreign key to audit_event_types, so nothing constrains \
event_type at all and a typo would be stored rather than rejected"
  fi

  # The CHECK this replaced must stay gone. A migration that restated it --
  # which is exactly what a branch written before the lookup table would do --
  # would re-impose its own frozen list on top of the table and silently forbid
  # every event type added since.
  check_count="$(sql_ro "SELECT count(*) FROM pg_constraint \
    WHERE conrelid = 'public.audit_logs'::regclass AND contype = 'c' \
    AND conname = 'audit_logs_event_type_check'" | tr -d ' ')"
  # `== "0"` and not `-eq 0`: bash evaluates an empty string as arithmetic zero,
  # so `-eq 0` would report ok when the query above failed and returned nothing
  # -- a check that passes hardest exactly when it has stopped working. The two
  # comparisons above are safe from this because an empty string is not >= 1.
  if [[ ${check_count} == "0" ]]; then
    record_case "schema/audit-event-type-check-retired" ok
  else
    record_case "schema/audit-event-type-check-retired" fail \
      "audit_logs_event_type_check is back alongside the lookup table; whichever \
list it froze now overrides the table, and event types added since are dropped"
  fi

  # --- the profile-config bootstrap ran exactly once ----------------------
  # main.rs:145 inserts a version when `get_latest_profile_config_version()`
  # returns None. This is the baseline the restart stage compares against.
  local versions
  versions="$(sql_ro "SELECT count(*) FROM profile_config_versions" | tr -d ' ')"
  assert_eq "schema/profile-config-bootstrapped-once" "1" "${versions}"

  # --- byte-order collation is actually in force --------------------------
  # lc_collate=C is what makes every "alphabetical" list in the frontend an
  # assertion rather than a hope. Under a UTF-8 collation 'B' sorts before 'a';
  # under C it does not, and that difference is the check.
  assert_eq "schema/collation-is-byte-order" "B|a" \
    "$(sql_ro "SELECT string_agg(v, '|' ORDER BY v) FROM (VALUES ('a'),('B')) AS t(v)" | tr -d ' ')"

  # --- the timezone the server sees ---------------------------------------
  # chrono::Local silently falls back to UTC when tzdata is absent, which would
  # make every timezone assertion in the suite a no-op that passes.
  assert_eq "schema/timezone-is-not-utc" "${STACK_TZ}" \
    "$(sql_ro "SHOW timezone" | tr -d ' ')"

  emit_junit schema "encoding=${PG_ENCODING}" "migrations=${declared}"
}

# ===========================================================================
# toolpass -- the ToolPass loader (#38), run five times over two extracts
# ===========================================================================
# `toolpass-load` moves the space's existing membership records -- 469 members,
# their cards, their ledger and 8,236 usage sessions -- into this schema. It is
# run twice for real: once well before the cutover, and once at the cutover with
# a fresh extract. Nothing in this repository exercised it against a database
# until this stage, and its unit tests cover only the pure mapping functions.
#
# That gap hid a defect of exactly the shape a unit test cannot see. The sessions
# phase was idempotent at the *phase* level -- skip every session if any migrated
# session already exists -- and the ledger phase at the *member* level. Both are
# correct for re-running one extract and both are wrong for the run that matters:
# the cutover extract is a superset of the first, so the rows it exists to carry
# are precisely the ones belonging to members the first load already created. The
# cutover would have committed none of them, printed `sessions: 0`, and exited
# zero.
#
# So the oracle is a *sequence*, which is the only thing that can tell a
# per-row upsert from a phase-level skip:
#
#   1. load the first extract into an empty database
#   2. dry-run the cutover extract -- it must count the new rows and write none
#   3. load the cutover extract -- the new rows arrive, including an existing
#      member's
#   4. load it again -- nothing arrives, nothing duplicates
#   5. into a second database holding the first extract, load it with ITSELF
#      as the `--baseline` -- nothing it carries that the database lacks arrives
#   6. into a third, load the first extract and then the cutover extract with
#      the first as its `--baseline` -- the path a nightly sync takes
#
# Steps 3 to 5 also hold the loader to "CS:S wins" on grants and tier
# assignments. ToolPass stays in use beside CS:S until it is retired and the
# loader is re-run to carry across what is new there, so a waiver or a tier
# assignment may only ever be ADDED. The cutover extract rewords one grant and
# moves one tier that the first load already wrote (the driver proves the two
# extracts disagree); after steps 3 and 4 the database must still say what the
# first extract said. That is insert-if-absent, and the suite's no-SQL-writes
# rule is why it is shown with ToolPass changing its mind instead of an admin
# editing the row: to the loader the two are the same thing, an existing row
# that differs from the extract.
#
# Step 5 is the half insert-if-absent cannot give. Revoking a waiver in CS:S
# DELETES the row, so a revoked grant and a never-imported one look alike and
# the next run would re-grant it. `--baseline` is the previous extract: a grant
# it carried has been offered once and is not offered again. The same goes for
# a member: one the baseline carried who has no account was deleted in CS:S, and
# is not created again, with nothing of theirs. Loading the cutover extract over
# the first with itself as the baseline states both without a write: whatever
# the database lacks of it reads as removed, and none of it arrives.
#
# Roles follow the same rule, and step 6 is the path a nightly sync actually
# takes: the first extract loaded, then the cutover extract loaded behind it as
# the baseline. The cutover extract swaps two members' roles (the driver proves
# it does). A member's tier is offered once: behind the baseline neither moves,
# although ToolPass now calls Bruno a member -- which is a member whose
# membership lapsed in CS:S not being handed `active` back by the next sync.
# Steps 1 and 3 pin the other two branches of the same rule: an account the
# loader creates gets the tier the extract gives it; an account that was there
# before ToolPass listed it is raised and never lowered, to one tier and not two.
#
# Every row count is asserted twice over, from both sides: against the loader's
# own `counts:` report (what an operator reads, and what said `sessions: 0`) and
# against the database (what is actually there). Either alone can agree with a
# defect -- a loader that inserted nothing and reported nothing is consistent --
# and the totals come from the fixture driver's read-back of the SQLite it wrote,
# so no number in this stage is restated from the same place twice.
#
# Runs against a scratch database of its own (scratch_db_create), so it neither
# leaves a migration admin in the world the later stages assert over nor depends
# on where it sits in the order. It needs Postgres and not the server.
#
# Observed failing, which is the only thing that makes any of it worth running:
# driven against a simulated loader with the old phase-level and member-level
# guards, nine cases fire -- `cutover-load-reports-only-what-is-new`,
# `cutover-load-holds-every-session`, the two ledger equivalents,
# `re-load-imports-no-ledger-entry`, `re-load-leaves-the-session-total`,
# `dry-run-counts-the-new-sessions`, and both `an-existing-members-new-*-arrived`
# cases. Against the per-row upsert, none of them do.
#
# And for the CS:S-wins cases: with the two conflict clauses put back to
# `do_update`, ten fire: the `leaves-an-existing-grant-as-first-loaded` and
# `-tier-as-first-loaded` cases after both the cutover load and the re-load, and
# the dry-run, cutover and re-load grant and tier-assignment counts. With the
# baseline ignored, six fire: `baseline-load-reports-only-the-new-grants`,
# `baseline-load-holds-only-the-new-grants`,
# `a-grant-the-baseline-carried-is-not-granted-again` and the tier equivalent
# of each.
#
# What this does not prove: anything about the transform that produces the staged
# SQLite. That is a separate program, outside this repository, and the fixture
# here is this suite's statement of the schema it must emit. Nor that a revoke
# in CS:S leaves the row absent -- that is `revoke_waiver`'s DELETE, which the
# `waivers` stage drives through the API; step 5 starts from "absent".

# toolpass_manifest <file> <key> -- one count the fixture driver read back out of
# the staged SQLite it had just written.
toolpass_manifest() {
  sed -n "s/^$2=//p" "$1"
}

# toolpass_reported <log> <field> -- one field of the loader's own `counts:` line.
#
# The loader prints its `Counts` with `{:?}`, which is what an operator sees and
# therefore what is worth asserting on. A renamed field shows up here as an empty
# value rather than a zero, so it fails as "expected [2], got []" rather than
# quietly agreeing with a loader that did nothing.
toolpass_reported() {
  sed -n 's/.*counts: Counts {\(.*\)}.*/\1/p' "$1" \
    | tr ',' '\n' \
    | sed -n "s/^ *$2: \([0-9]*\) *$/\1/p"
}

stage_toolpass() {
  cases_begin toolpass
  stack_paths

  if ! pg_ready; then
    record_case "toolpass/postgres-is-up" fail "no database to load into; run the up stage first"
    emit_junit toolpass
    return 1
  fi
  record_case "toolpass/postgres-is-up" ok

  # e2e/build.sh installs it. Asserted rather than assumed: without it every
  # `run_loader` below fails in a way that reads as a broken loader.
  if [[ ! -x "${ROOT}/e2e/artifacts/toolpass-load" ]]; then
    record_case "toolpass/loader-is-built" fail \
      "e2e/artifacts/toolpass-load is missing; e2e/build.sh installs it beside css-server"
    emit_junit toolpass
    return 1
  fi
  record_case "toolpass/loader-is-built" ok

  local db="css_e2e_toolpass"
  local gen1="${STACK_DIR}/toolpass-gen1.sqlite"
  local gen2="${STACK_DIR}/toolpass-gen2.sqlite"
  local manifest="${STACK_DIR}/toolpass-manifest.env"

  # The fixtures, and the driver's own proof that the second extract adds rows
  # the first did not -- without which every "the new rows arrived" assertion
  # below would be zero against zero.
  run_node toolpass.mjs >"${OUT}/logs/toolpass-fixture.log" 2>&1 || true
  absorb_driver_cases || true

  if [[ ! -s ${manifest} ]] || [[ ! -s ${gen1} ]] || [[ ! -s ${gen2} ]]; then
    record_case "toolpass/fixtures-were-written" fail \
      "the driver left no staged SQLite; see logs/toolpass-fixture.log"
    emit_junit toolpass
    return 1
  fi
  record_case "toolpass/fixtures-were-written" ok

  local want_users1 want_cards1 want_ledger1 want_sessions1
  local want_users2 want_cards2 want_ledger2 want_sessions2
  local want_waivers1 want_waivers2 want_assign1 want_assign2
  want_users1="$(toolpass_manifest "${manifest}" gen1.users)"
  want_cards1="$(toolpass_manifest "${manifest}" gen1.cards)"
  want_ledger1="$(toolpass_manifest "${manifest}" gen1.ledger)"
  want_sessions1="$(toolpass_manifest "${manifest}" gen1.sessions)"
  want_users2="$(toolpass_manifest "${manifest}" gen2.users)"
  want_cards2="$(toolpass_manifest "${manifest}" gen2.cards)"
  want_ledger2="$(toolpass_manifest "${manifest}" gen2.ledger)"
  want_sessions2="$(toolpass_manifest "${manifest}" gen2.sessions)"
  want_waivers1="$(toolpass_manifest "${manifest}" gen1.waivers)"
  want_waivers2="$(toolpass_manifest "${manifest}" gen2.waivers)"
  want_assign1="$(toolpass_manifest "${manifest}" gen1.tier_assignments)"
  want_assign2="$(toolpass_manifest "${manifest}" gen2.tier_assignments)"

  # The grant and the tier `tp-1` (Ada) holds on the one migrated tool, as the
  # database has them. Named queries because four cases read each.
  local q_ada_reason q_ada_tier q_grants_of
  q_ada_reason="SELECT w.reason FROM training_waivers w JOIN users u ON u.id = w.user_id WHERE u.email = 'ada.toolpass@e2e.invalid'"
  q_ada_tier="SELECT t.name FROM tool_tier_assignments a JOIN tool_rate_tiers t ON t.id = a.tier_id JOIN users u ON u.id = a.user_id WHERE u.email = 'ada.toolpass@e2e.invalid'"
  q_grants_of="SELECT count(*) FROM training_waivers w JOIN users u ON u.id = w.user_id WHERE u.email ="
  # Every role an account holds, sorted: one name when it holds one tier, so a
  # second tier added beside the first shows as two.
  local q_roles_of
  q_roles_of="SELECT coalesce(string_agg(r.name, ',' ORDER BY r.name), '') FROM user_roles ur JOIN roles r ON r.id = ur.role_id JOIN users u ON u.id = ur.user_id WHERE u.email ="

  scratch_db_create "${db}"

  # --- 1. the first extract, into an empty database ------------------------
  local log1="${OUT}/logs/toolpass-load-1.log"
  if run_loader "${db}" "${gen1}" >"${log1}" 2>&1; then
    record_case "toolpass/first-load-succeeds" ok
  else
    record_case "toolpass/first-load-succeeds" fail "see logs/$(basename "${log1}")"
  fi

  # The loader carries the migrations itself and ran them on a virgin database,
  # which is the only place that claim is tested -- everywhere else the server
  # has already migrated before anything looks.
  local declared applied
  declared="$(find "${ROOT}/server/migrations" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')"
  applied="$(sql_ro "SELECT count(*) FROM __diesel_schema_migrations" "${db}" | tr -d ' ')"
  assert_eq "toolpass/loader-applies-every-migration" "${declared}" "${applied}"

  assert_eq "toolpass/first-load-reports-its-sessions" "${want_sessions1}" \
    "$(toolpass_reported "${log1}" sessions)"
  assert_eq "toolpass/first-load-reports-its-ledger" "${want_ledger1}" \
    "$(toolpass_reported "${log1}" ledger)"
  assert_eq "toolpass/first-load-reports-its-users" "${want_users1}" \
    "$(toolpass_reported "${log1}" users)"
  assert_eq "toolpass/first-load-wrote-its-sessions" "${want_sessions1}" \
    "$(sql_ro "SELECT count(*) FROM tool_usage_sessions" "${db}" | tr -d ' ')"
  assert_eq "toolpass/first-load-wrote-its-ledger" "${want_ledger1}" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger" "${db}" | tr -d ' ')"
  assert_eq "toolpass/first-load-wrote-its-cards" "${want_cards1}" \
    "$(sql_ro "SELECT count(*) FROM user_cards" "${db}" | tr -d ' ')"
  # Plus the migration system user, which the loader creates to own the migrated
  # tools and act on the waivers. Stated as +1 rather than as a bare number so a
  # second one appearing is a failure rather than a number somebody adjusts.
  assert_eq "toolpass/first-load-wrote-its-users" "$((want_users1 + 1))" \
    "$(sql_ro "SELECT count(*) FROM users" "${db}" | tr -d ' ')"
  # Roles: the legacy ToolPass names land on the tier ladder, one tier each.
  assert_eq "toolpass/first-load-reports-a-role-per-user" "${want_users1}" \
    "$(toolpass_reported "${log1}" roles)"
  assert_eq "toolpass/first-load-makes-a-member-active" "active" \
    "$(sql_ro "${q_roles_of} 'ada.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/first-load-makes-a-newbie-a-guest" "guest" \
    "$(sql_ro "${q_roles_of} 'bruno.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/first-load-reports-its-grants" "${want_waivers1}" \
    "$(toolpass_reported "${log1}" waivers)"
  assert_eq "toolpass/first-load-reports-its-tier-assignments" "${want_assign1}" \
    "$(toolpass_reported "${log1}" assignments)"
  assert_eq "toolpass/first-load-wrote-its-grants" "${want_waivers1}" \
    "$(sql_ro "SELECT count(*) FROM training_waivers" "${db}" | tr -d ' ')"
  assert_eq "toolpass/first-load-wrote-its-tier-assignments" "${want_assign1}" \
    "$(sql_ro "SELECT count(*) FROM tool_tier_assignments" "${db}" | tr -d ' ')"
  # What the first load wrote for the row the cutover extract disagrees about.
  # Read here, from the database, so the "still as first loaded" cases below
  # compare against what was there and not against a literal from the fixture.
  local ada_reason1 ada_tier1
  ada_reason1="$(sql_ro "${q_ada_reason}" "${db}")"
  ada_tier1="$(sql_ro "${q_ada_tier}" "${db}")"
  if [[ -n ${ada_reason1} ]] && [[ -n ${ada_tier1} ]]; then
    record_case "toolpass/first-load-wrote-the-grant-the-cutover-rewords" ok
  else
    record_case "toolpass/first-load-wrote-the-grant-the-cutover-rewords" fail \
      "reason [${ada_reason1}], tier [${ada_tier1}]: nothing to be left alone"
  fi

  # --- 2. the cutover extract as a dry run, which must write nothing -------
  # The property an operator leans on before committing a load of real member
  # records, and it had no coverage. Both halves are asserted: that it counted
  # the rows it would have written (else it proves nothing about rollback) and
  # that it wrote none of them.
  local logdry="${OUT}/logs/toolpass-load-dry.log"
  run_loader "${db}" "${gen2}" --dry-run >"${logdry}" 2>&1 || true
  assert_eq "toolpass/dry-run-counts-the-new-sessions" \
    "$((want_sessions2 - want_sessions1))" "$(toolpass_reported "${logdry}" sessions)"
  # awk rather than `grep -c`, which exits non-zero when it finds nothing: that
  # status would have to be swallowed, and a swallowed status is how a stage ends
  # up asserting against an empty string it cannot distinguish from a zero.
  assert_eq "toolpass/dry-run-says-it-rolled-back" "1" \
    "$(awk '/rolled back, nothing written/ { n++ } END { print n + 0 }' "${logdry}")"
  assert_eq "toolpass/dry-run-wrote-no-session" "${want_sessions1}" \
    "$(sql_ro "SELECT count(*) FROM tool_usage_sessions" "${db}" | tr -d ' ')"
  assert_eq "toolpass/dry-run-wrote-no-ledger-entry" "${want_ledger1}" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger" "${db}" | tr -d ' ')"
  assert_eq "toolpass/dry-run-wrote-no-user" "$((want_users1 + 1))" \
    "$(sql_ro "SELECT count(*) FROM users" "${db}" | tr -d ' ')"
  # The dry run is what a scheduled sync reports from, so its grant and tier
  # counts have to be the delta and not the size of the extract.
  assert_eq "toolpass/dry-run-counts-the-new-grants" \
    "$((want_waivers2 - want_waivers1))" "$(toolpass_reported "${logdry}" waivers)"
  assert_eq "toolpass/dry-run-counts-the-new-tier-assignments" \
    "$((want_assign2 - want_assign1))" "$(toolpass_reported "${logdry}" assignments)"
  assert_eq "toolpass/dry-run-wrote-no-grant" "${want_waivers1}" \
    "$(sql_ro "SELECT count(*) FROM training_waivers" "${db}" | tr -d ' ')"

  # --- 3. the cutover load -------------------------------------------------
  local log2="${OUT}/logs/toolpass-load-2.log"
  if run_loader "${db}" "${gen2}" >"${log2}" 2>&1; then
    record_case "toolpass/cutover-load-succeeds" ok
  else
    record_case "toolpass/cutover-load-succeeds" fail "see logs/$(basename "${log2}")"
  fi

  assert_eq "toolpass/cutover-load-reports-only-what-is-new" \
    "$((want_sessions2 - want_sessions1))" "$(toolpass_reported "${log2}" sessions)"
  assert_eq "toolpass/cutover-load-reports-only-new-ledger-entries" \
    "$((want_ledger2 - want_ledger1))" "$(toolpass_reported "${log2}" ledger)"
  assert_eq "toolpass/cutover-load-holds-every-session" "${want_sessions2}" \
    "$(sql_ro "SELECT count(*) FROM tool_usage_sessions" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-holds-every-ledger-entry" "${want_ledger2}" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-holds-every-user" "$((want_users2 + 1))" \
    "$(sql_ro "SELECT count(*) FROM users" "${db}" | tr -d ' ')"
  # Roles, with no baseline: both accounts were there before this load, and
  # nothing says an earlier load offered them a tier. Bruno, whom ToolPass now
  # calls a member, is raised -- to one tier, his old one gone. Ada, whom it now
  # calls a newbie, is not lowered and gains no second tier. Cleo is created.
  assert_eq "toolpass/cutover-load-raises-an-account-toolpass-newly-ranks-higher" "active" \
    "$(sql_ro "${q_roles_of} 'bruno.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-never-lowers-an-account" "active" \
    "$(sql_ro "${q_roles_of} 'ada.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-gives-a-new-member-their-role" "active" \
    "$(sql_ro "${q_roles_of} 'cleo.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-reports-the-roles-it-wrote" \
    "$((want_users2 - want_users1 + 1))" "$(toolpass_reported "${log2}" roles)"
  assert_eq "toolpass/cutover-load-reports-only-new-grants" \
    "$((want_waivers2 - want_waivers1))" "$(toolpass_reported "${log2}" waivers)"
  assert_eq "toolpass/cutover-load-reports-only-new-tier-assignments" \
    "$((want_assign2 - want_assign1))" "$(toolpass_reported "${log2}" assignments)"
  assert_eq "toolpass/cutover-load-holds-every-grant" "${want_waivers2}" \
    "$(sql_ro "SELECT count(*) FROM training_waivers" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-holds-every-tier-assignment" "${want_assign2}" \
    "$(sql_ro "SELECT count(*) FROM tool_tier_assignments" "${db}" | tr -d ' ')"
  # Bruno had no grant after the first load and is not a new member: the grant a
  # sync exists to carry.
  assert_eq "toolpass/an-existing-members-new-grant-arrived" "1" \
    "$(sql_ro "${q_grants_of} 'bruno.toolpass@e2e.invalid'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/cutover-load-leaves-an-existing-grant-as-first-loaded" \
    "${ada_reason1}" "$(sql_ro "${q_ada_reason}" "${db}")"
  assert_eq "toolpass/cutover-load-leaves-an-existing-tier-as-first-loaded" \
    "${ada_tier1}" "$(sql_ro "${q_ada_tier}" "${db}")"

  # The two rows the old code dropped, named individually. A total can be right
  # for the wrong reason; these cannot. `tps-3` and `toolpass:txn:tp-1:3` belong
  # to a member the first load created, which is what made them invisible to a
  # phase-level and a member-level guard respectively.
  assert_eq "toolpass/an-existing-members-new-session-arrived" "1" \
    "$(sql_ro "SELECT count(*) FROM tool_usage_sessions WHERE source_reference = 'tps-3'" "${db}" | tr -d ' ')"
  assert_eq "toolpass/an-existing-members-new-ledger-entry-arrived" "1" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger WHERE external_reference = 'toolpass:txn:tp-1:3'" "${db}" | tr -d ' ')"

  # The cutover extract repeats one session and one ledger identifier -- the
  # transform that produces it runs outside this repository and promises no
  # uniqueness, and the loader batches 2000 rows per statement. So the totals
  # just asserted are also the claim that a repeated row inside one batch loads
  # once instead of aborting a cutover halfway through. That claim is only worth
  # anything if the extract really does repeat something, which is this case.
  local rows_sessions2 rows_ledger2
  rows_sessions2="$(toolpass_manifest "${manifest}" gen2.sessions_rows)"
  rows_ledger2="$(toolpass_manifest "${manifest}" gen2.ledger_rows)"
  if [[ ${rows_sessions2} -gt ${want_sessions2} ]] && [[ ${rows_ledger2} -gt ${want_ledger2} ]]; then
    record_case "toolpass/the-cutover-extract-repeats-a-staged-row" ok
  else
    record_case "toolpass/the-cutover-extract-repeats-a-staged-row" fail \
      "nothing is repeated: ${rows_sessions2}/${want_sessions2} session and ${rows_ledger2}/${want_ledger2} ledger rows-per-identifier"
  fi

  # --- 4. the same extract again, which must change nothing ----------------
  # The other half of idempotency, and the one the old code had: the fix must not
  # buy "imports what is new" at the price of "imports it twice".
  local log3="${OUT}/logs/toolpass-load-3.log"
  if run_loader "${db}" "${gen2}" >"${log3}" 2>&1; then
    record_case "toolpass/re-load-succeeds" ok
  else
    record_case "toolpass/re-load-succeeds" fail "see logs/$(basename "${log3}")"
  fi

  assert_eq "toolpass/re-load-imports-no-session" "0" "$(toolpass_reported "${log3}" sessions)"
  assert_eq "toolpass/re-load-imports-no-ledger-entry" "0" "$(toolpass_reported "${log3}" ledger)"
  assert_eq "toolpass/re-load-imports-no-user" "0" "$(toolpass_reported "${log3}" users)"
  assert_eq "toolpass/re-load-writes-no-role" "0" "$(toolpass_reported "${log3}" roles)"
  assert_eq "toolpass/re-load-leaves-the-session-total" "${want_sessions2}" \
    "$(sql_ro "SELECT count(*) FROM tool_usage_sessions" "${db}" | tr -d ' ')"
  assert_eq "toolpass/re-load-leaves-the-ledger-total" "${want_ledger2}" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger" "${db}" | tr -d ' ')"
  assert_eq "toolpass/re-load-reports-no-grant" "0" "$(toolpass_reported "${log3}" waivers)"
  assert_eq "toolpass/re-load-reports-no-tier-assignment" "0" \
    "$(toolpass_reported "${log3}" assignments)"
  assert_eq "toolpass/re-load-leaves-an-existing-grant-as-first-loaded" \
    "${ada_reason1}" "$(sql_ro "${q_ada_reason}" "${db}")"
  assert_eq "toolpass/re-load-leaves-an-existing-tier-as-first-loaded" \
    "${ada_tier1}" "$(sql_ro "${q_ada_tier}" "${db}")"

  # --- and the migrated cards are sealed (#108) ----------------------------
  # The loader is the one writer of cards that does not go through the API, so
  # the cards stage's "every card is sealed" says nothing about it. It seals with
  # keys handed to it on the command line; a loader that wrote a NULL blind index
  # would produce rows no swipe could ever resolve, silently.
  assert_eq "toolpass/every-migrated-card-arrived" "${want_cards2}" \
    "$(sql_ro "SELECT count(*) FROM user_cards" "${db}" | tr -d ' ')"
  assert_eq "toolpass/every-migrated-card-is-sealed" "0" \
    "$(sql_ro "SELECT count(*) FROM user_cards WHERE code_bidx IS NULL OR code_encrypted IS NULL" "${db}" | tr -d ' ')"

  # --- 5. things removed in CS:S stay removed ------------------------------
  # See the stage header. A second database holds the first extract; the cutover
  # extract is then loaded with ITSELF as the baseline, so everything in it has
  # "been offered before". What this database lacks of it was therefore removed
  # in CS:S: Bruno's grant and tier, and Cleo altogether.
  local db_base="css_e2e_toolpass_baseline"
  local log4a="${OUT}/logs/toolpass-load-baseline-1.log"
  local log4="${OUT}/logs/toolpass-load-baseline.log"
  scratch_db_create "${db_base}"
  if run_loader "${db_base}" "${gen1}" >"${log4a}" 2>&1 \
    && run_loader "${db_base}" "${gen2}" --baseline "${gen2}" >"${log4}" 2>&1; then
    record_case "toolpass/baseline-load-succeeds" ok
  else
    record_case "toolpass/baseline-load-succeeds" fail \
      "see logs/$(basename "${log4a}") and logs/$(basename "${log4}")"
  fi
  # A grant revoked in CS:S: Bruno has an account and no grant, and the baseline
  # carried one. Step 3 is the control -- there, with no baseline, it arrives.
  assert_eq "toolpass/a-grant-the-baseline-carried-is-not-granted-again" "0" \
    "$(sql_ro "${q_grants_of} 'bruno.toolpass@e2e.invalid'" "${db_base}" | tr -d ' ')"
  assert_eq "toolpass/baseline-load-reports-no-grant" "0" "$(toolpass_reported "${log4}" waivers)"
  assert_eq "toolpass/baseline-load-reports-no-tier-assignment" "0" \
    "$(toolpass_reported "${log4}" assignments)"
  assert_eq "toolpass/baseline-load-leaves-the-grants-as-they-were" "${want_waivers1}" \
    "$(sql_ro "SELECT count(*) FROM training_waivers" "${db_base}" | tr -d ' ')"
  assert_eq "toolpass/baseline-load-leaves-the-tier-assignments-as-they-were" "${want_assign1}" \
    "$(sql_ro "SELECT count(*) FROM tool_tier_assignments" "${db_base}" | tr -d ' ')"
  # A member deleted in CS:S: the baseline carried Cleo and she has no account.
  # She is not created again, and nothing of hers arrives -- no card, no money.
  assert_eq "toolpass/a-member-deleted-in-css-is-not-created-again" "0" \
    "$(sql_ro "SELECT count(*) FROM users WHERE email = 'cleo.toolpass@e2e.invalid'" "${db_base}" | tr -d ' ')"
  assert_eq "toolpass/baseline-load-reports-no-user" "0" "$(toolpass_reported "${log4}" users)"
  assert_eq "toolpass/baseline-load-reports-who-it-left-deleted" \
    "$((want_users2 - want_users1))" "$(toolpass_reported "${log4}" left_deleted)"
  assert_eq "toolpass/baseline-load-holds-the-users-it-had" "$((want_users1 + 1))" \
    "$(sql_ro "SELECT count(*) FROM users" "${db_base}" | tr -d ' ')"
  assert_eq "toolpass/a-deleted-members-card-does-not-come-back" "${want_cards1}" \
    "$(sql_ro "SELECT count(*) FROM user_cards" "${db_base}" | tr -d ' ')"
  assert_eq "toolpass/a-deleted-members-ledger-does-not-come-back" "0" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger WHERE external_reference = 'toolpass:txn:tp-3:1'" "${db_base}" | tr -d ' ')"
  # And only that is held back: what is new for a member who is still here
  # arrives as it does anywhere else.
  assert_eq "toolpass/baseline-load-still-brings-an-existing-members-new-ledger" "1" \
    "$(sql_ro "SELECT count(*) FROM membership_ledger WHERE external_reference = 'toolpass:txn:tp-1:3'" "${db_base}" | tr -d ' ')"

  # --- 6. the nightly path: the first extract, then the cutover behind it ---
  # See the stage header. Both accounts exist and the baseline carried both, so
  # neither role moves although the cutover extract swapped them.
  local db_night="css_e2e_toolpass_nightly"
  local log5="${OUT}/logs/toolpass-load-nightly-1.log"
  local log6="${OUT}/logs/toolpass-load-nightly-2.log"
  scratch_db_create "${db_night}"
  if run_loader "${db_night}" "${gen1}" >"${log5}" 2>&1 \
    && run_loader "${db_night}" "${gen2}" --baseline "${gen1}" >"${log6}" 2>&1; then
    record_case "toolpass/nightly-loads-succeed" ok
  else
    record_case "toolpass/nightly-loads-succeed" fail \
      "see logs/$(basename "${log5}") and logs/$(basename "${log6}")"
  fi
  # The precondition first: he WAS a guest after the first load, in this
  # database, so "still a guest" below is the role surviving and not a role
  # that never arrived.
  assert_eq "toolpass/nightly-first-load-wrote-the-roles" "${want_users1}" \
    "$(toolpass_reported "${log5}" roles)"
  assert_eq "toolpass/a-role-the-baseline-carried-is-not-raised-again" "guest" \
    "$(sql_ro "${q_roles_of} 'bruno.toolpass@e2e.invalid'" "${db_night}" | tr -d ' ')"
  assert_eq "toolpass/a-role-the-baseline-carried-is-not-lowered-either" "active" \
    "$(sql_ro "${q_roles_of} 'ada.toolpass@e2e.invalid'" "${db_night}" | tr -d ' ')"
  assert_eq "toolpass/nightly-load-gives-only-the-new-member-a-role" \
    "$((want_users2 - want_users1))" "$(toolpass_reported "${log6}" roles)"
  assert_eq "toolpass/nightly-load-creates-the-new-member-with-their-role" "active" \
    "$(sql_ro "${q_roles_of} 'cleo.toolpass@e2e.invalid'" "${db_night}" | tr -d ' ')"
  assert_eq "toolpass/nightly-load-reports-only-the-new-grants" \
    "$((want_waivers2 - want_waivers1))" "$(toolpass_reported "${log6}" waivers)"
  assert_eq "toolpass/nightly-load-holds-every-grant" "${want_waivers2}" \
    "$(sql_ro "SELECT count(*) FROM training_waivers" "${db_night}" | tr -d ' ')"
  assert_eq "toolpass/a-grant-the-baseline-did-not-carry-arrives" "1" \
    "$(sql_ro "${q_grants_of} 'bruno.toolpass@e2e.invalid'" "${db_night}" | tr -d ' ')"
  assert_eq "toolpass/nightly-load-finds-nobody-deleted" "0" \
    "$(toolpass_reported "${log6}" left_deleted)"

  emit_junit toolpass "driver=toolpass.mjs" "database=${db}" "loads=8"
}

# ===========================================================================
# restart -- the idempotence nothing else can see
# ===========================================================================
# `main.rs`'s profile-config bootstrap is not tracked by diesel. It reads
# `get_latest_profile_config_version()` and inserts when the answer is None. A
# second boot must find Some and insert nothing. If that guard ever inverts,
# `profile_config_versions` grows a row per boot -- and no unit test, no
# contract test and no fuzz run would notice, because each of them only ever
# sees one boot.
stage_restart() {
  cases_begin restart
  stack_paths

  local before after mig_before mig_after config_before config_after
  before="$(sql_ro "SELECT count(*) FROM profile_config_versions" | tr -d ' ')"
  mig_before="$(sql_ro "SELECT count(*) FROM __diesel_schema_migrations" | tr -d ' ')"
  config_before="$(cksum <"${STACK_DIR}/config.toml")"

  if [[ -z ${before} ]]; then
    record_case "restart/baseline-read" fail "could not read the baseline; the stack is not up"
    emit_junit restart
    return 1
  fi
  record_case "restart/baseline-read" ok

  stop_server
  # A stopped server that never actually stopped would make the restart a
  # no-op and every assertion below pass for the wrong reason.
  if wait_for "css-server to stop" 30 server_stopped; then
    record_case "restart/server-stopped" ok
  else
    record_case "restart/server-stopped" fail "still answering /status after 30s"
    emit_junit restart
    return 1
  fi

  start_server
  if wait_for "css-server" 120 server_ready; then
    record_case "restart/server-booted-again" ok
  else
    record_case "restart/server-booted-again" fail "second boot never answered /status"
    collect_server_log
    emit_junit restart
    return 1
  fi

  after="$(sql_ro "SELECT count(*) FROM profile_config_versions" | tr -d ' ')"
  mig_after="$(sql_ro "SELECT count(*) FROM __diesel_schema_migrations" | tr -d ' ')"

  assert_eq "restart/profile-config-not-duplicated" "${before}" "${after}"
  assert_eq "restart/migrations-not-reapplied" "${mig_before}" "${mig_after}"

  # The configuration file is the operator's. A boot must not edit it.
  #
  # `AppConfig::from_file` rewrites it in place when a field is missing --
  # backing the original up first, but still replacing what somebody wrote with
  # a merge of their values and a set of defaults, and then refusing to start.
  # For a while this suite was protected from that by mounting the file
  # read-only, which is protection by accident: it went away the moment the
  # mount had to become writable for update_profile_config to work.
  #
  # A checksum is the whole check. It notices the rewrite, and it notices any
  # other write nobody expected.
  config_after="$(cksum <"${STACK_DIR}/config.toml")"
  assert_eq "restart/config-file-untouched-by-boot" "${config_before}" "${config_after}"
  if [[ -n "$(find "${STACK_DIR}" -maxdepth 1 -name 'config.toml.*.backup' 2>/dev/null)" ]]; then
    record_case "restart/no-config-backup-was-written" fail \
      "the loader took the rewrite path; it backed the config up and refused to start"
  else
    record_case "restart/no-config-backup-was-written" ok
  fi

  # And the versions that do exist are a contiguous run from 1. A bootstrap
  # that inserted and then rolled back would leave the count right and the
  # numbering wrong, which is exactly the shape the Tier 9 oracle models.
  assert_eq "restart/versions-are-contiguous-from-1" "1" \
    "$(sql_ro "SELECT CASE WHEN min(version) = 1 AND max(version) = count(*) THEN 1 ELSE 0 END FROM profile_config_versions" | tr -d ' ')"

  collect_server_log
  emit_junit restart
}

server_stopped() { ! server_ready; }

# ===========================================================================
# health -- the two endpoints main.rs composes outside /api

# ===========================================================================
# contract -- the authorization surface, against a real database
# ===========================================================================
# Everything the offline Tier 4 matrix structurally cannot answer: that a valid
# credential is *accepted*, that the 24 device pairs it deferred are refused
# with 401 rather than faulting, and what the application does with input a
# LATIN1 cluster refuses to store. The driver carries the reasoning.
stage_contract() {
  cases_begin contract
  stack_paths

  if ! server_ready; then
    record_case "contract/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit contract
    return 1
  fi
  record_case "contract/stack-is-up" ok

  # The driver's exit status is deliberately ignored here and its cases are
  # absorbed instead: "the driver exited 1" is not a test report, and a driver
  # that failed one case out of forty should show one failure.
  run_node contract.mjs >"${OUT}/logs/contract.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit contract "driver=contract.mjs"
}

# ===========================================================================
# mfa -- Tier 6, the second factor against a real HMAC and a real database
# ===========================================================================
# The only stage that can answer whether a second factor actually gates the
# JWT. Everything cheaper stops one step short of it: the unit tests verify a
# code against a secret with no user, the contract matrix proves the eleven MFA
# routes refuse an anonymous caller but never that one accepts a legitimate
# credential, and the browser tier runs against a fake that accepts a constant.
#
# Placed after `contract` because it registers its own accounts and needs
# nothing the earlier stages leave behind, and before `fuzz` because fuzz
# hammers the same endpoints with hostile input -- a real defect found here
# reads far better than the same defect found as a 500 in a fuzz log.
stage_mfa() {
  cases_begin mfa
  stack_paths

  if ! server_ready; then
    record_case "mfa/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit mfa
    return 1
  fi
  record_case "mfa/stack-is-up" ok

  run_node mfa.mjs >"${OUT}/logs/mfa.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit mfa "driver=mfa.mjs"
}

# ===========================================================================
# fuzz -- Tier 7, seeded, against the live stack
# ===========================================================================
# The cheapest defect-per-line in this suite. Three oracles that need no model
# of any endpoint -- no 5xx, well-formed envelope, still alive -- applied to
# all 164 of them. The driver carries the reasoning and the replay caveat.
stage_mail() {
  cases_begin mail
  stack_paths

  if ! server_ready; then
    record_case "mail/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit mail
    return 1
  fi
  record_case "mail/stack-is-up" ok

  # Recorded as its own case rather than left for the driver to discover. A sink
  # that never started makes every assertion below fail with "no message
  # arrived", which reads as a broken mailer rather than a missing fixture.
  if tcp_open "${SMTP_PORT}"; then
    record_case "mail/sink-is-up" ok
  else
    record_case "mail/sink-is-up" fail "nothing is listening on ${SMTP_PORT}"
    emit_junit mail
    return 1
  fi

  # And it is THIS run's sink (#187): the certificate it presents over STARTTLS
  # is the one this run generated. A sink from an earlier run presents that
  # run's, the server refuses it, and every case below fails as "no mail
  # arrived" -- a password-reset bug to the reader, a stale process in fact.
  local expected presented
  expected=$(openssl x509 -in "${STACK_DIR}/smtp-cert.pem" -noout -fingerprint -sha256 2>/dev/null | cut -d= -f2)
  presented=$(openssl s_client -connect "127.0.0.1:${SMTP_PORT}" -starttls smtp </dev/null 2>/dev/null \
    | openssl x509 -noout -fingerprint -sha256 2>/dev/null | cut -d= -f2)
  if [[ -n ${expected} && ${presented} == "${expected}" ]]; then
    record_case "mail/sink-presents-this-runs-certificate" ok
  else
    record_case "mail/sink-presents-this-runs-certificate" fail \
      "the sink on ${SMTP_PORT} presents ${presented:-no certificate}; this run generated ${expected:-none}. A sink from an earlier run is holding the port (#187)."
    emit_junit mail
    return 1
  fi

  run_node mail.mjs >"${OUT}/logs/mail.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit mail "driver=mail.mjs"
}

# #118: a user's several addresses. Placed after mail because it reads the
# confirmation links the smtp sink received -- which address a link went to is
# the whole point (a secondary's link must reach the secondary, and a reset
# requested through an unconfirmed secondary must reach nobody).
stage_emails() {
  cases_begin emails
  stack_paths

  if ! server_ready; then
    record_case "emails/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit emails
    return 1
  fi
  record_case "emails/stack-is-up" ok

  if tcp_open "${SMTP_PORT}"; then
    record_case "emails/sink-is-up" ok
  else
    record_case "emails/sink-is-up" fail "nothing is listening on ${SMTP_PORT}"
    emit_junit emails
    return 1
  fi

  run_node emails.mjs >"${OUT}/logs/emails.log" 2>&1 || true
  absorb_driver_cases || true

  # Invariant, read straight from the database rather than through the API:
  # users.email is a trigger-maintained mirror of the primary user_emails row,
  # and a divergence would be invisible to every endpoint (they all read the
  # mirror). Zero rows means the mirror held for every account the battery has
  # created so far.
  local diverged
  diverged="$(sql_ro "SELECT count(*) FROM users u LEFT JOIN user_emails e ON e.user_id = u.id AND e.is_primary WHERE e.id IS NULL OR e.email IS DISTINCT FROM u.email OR e.verified_at IS DISTINCT FROM u.email_verified_at" | tr -d ' ')"
  if [[ ${diverged} == "0" ]]; then
    record_case "emails/users-email-mirrors-the-primary-row" ok
  else
    record_case "emails/users-email-mirrors-the-primary-row" fail "${diverged} user(s) whose users.email disagrees with their primary user_emails row"
  fi

  collect_server_log
  emit_junit emails "driver=emails.mjs"
}

# The mailing-list sync against css-groupsio-sink, a simulated Groups.io. Placed
# after mail because it reuses the running smtp sink to read a member's
# confirmation token (verifying makes them intended). The reconcile/webhook
# behaviour it proves would otherwise only surface as a 500 in the fuzz log.
stage_groupsio() {
  cases_begin groupsio
  stack_paths

  if ! server_ready; then
    record_case "groupsio/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit groupsio
    return 1
  fi
  record_case "groupsio/stack-is-up" ok

  # Its own case, for the same reason as mail's: a sink that never started makes
  # every assertion below fail as if the sync were broken rather than absent.
  if tcp_open "${GROUPSIO_PORT}"; then
    record_case "groupsio/sink-is-up" ok
  else
    record_case "groupsio/sink-is-up" fail "nothing is listening on ${GROUPSIO_PORT}"
    emit_junit groupsio
    return 1
  fi

  run_node groupsio.mjs >"${OUT}/logs/groupsio.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit groupsio "driver=groupsio.mjs"
}

# The membership dues ledger against css-stripe-sink, a simulated Stripe. Proves
# the full lifecycle with two oracles (ledger balance AND role): a signed
# invoice.paid grants membership, a missed renewal lapses it (never negative,
# login still works), cash restores it, an enrolled staff comes back as a plain
# member, the last admin is never demoted, a duplicate webhook posts once, the
# poll catches a withheld payment, and a forged signature is rejected. And
# membership plans (#270): two members paying the same money, one on a plan of
# their own, are charged different dues on different periods and lapse to
# different roles, while the default plan still charges what [membership] says.
# Then the Stripe link import (stripe_link_cases), and proposed role changes
# (proposals.mjs): a role change held for an administrator, applied, dismissed,
# superseded, and counted in the daily digest. Last, rules by how a member
# arrived (scopes.mjs): imported, signed up through checkout, or one person.
stage_stripe() {
  cases_begin stripe
  stack_paths

  if ! server_ready; then
    record_case "stripe/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit stripe
    return 1
  fi
  record_case "stripe/stack-is-up" ok

  if tcp_open "${STRIPE_PORT}"; then
    record_case "stripe/sink-is-up" ok
  else
    record_case "stripe/sink-is-up" fail "nothing is listening on ${STRIPE_PORT}"
    emit_junit stripe
    return 1
  fi

  run_node stripe.mjs >"${OUT}/logs/stripe.log" 2>&1 || true
  absorb_driver_cases || true

  stripe_link_cases

  # Proposed role changes (cutover todo 4): after stripe.mjs, whose members
  # are left as they are, because the modes it sets are site-wide.
  run_node proposals.mjs >"${OUT}/logs/proposals.log" 2>&1 || true
  absorb_driver_cases || true

  # Rules by how a member arrived (cutover todo 5). The real import links
  # three of scopes.mjs's people, so their arrival is the import's own doing;
  # the driver links its checkout members through the webhook. The database
  # is the second oracle for both; the driver reads the same through the API.
  run_node scopes.mjs setup >"${OUT}/logs/scopes-setup.log" 2>&1 || true
  absorb_driver_cases || true
  run_stripe_link --commit >"${OUT}/logs/scopes-import.log" 2>&1 || true
  assert_eq "stripe/link/the-import-marks-its-links-as-imports" "import import import" \
    "$(sql_ro "SELECT coalesce(string_agg(link_source, ' '), '') FROM user_stripe_customers WHERE customer_id ~ '^cus_scope_(ivo|ida|pat)_'" | tr -d '\n')"
  run_node scopes.mjs main >"${OUT}/logs/scopes.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "stripe/checkout-marks-its-links-as-checkout" "checkout checkout" \
    "$(sql_ro "SELECT coalesce(string_agg(link_source, ' '), '') FROM user_stripe_customers WHERE customer_id ~ '^cus_scope_(cara|cid)_'" | tr -d '\n')"

  # #297: the onboarding gate refuses to switch on while the space has no
  # course (onboarding.mjs refuse). It runs here because no space step exists
  # yet -- the database says so first, so a refusal cannot be for another
  # reason.
  assert_eq "stripe/onboarding-precondition-no-space-course" "0" \
    "$(sql_ro "SELECT count(*) FROM training_steps WHERE course = 'space'" | tr -d ' ')"
  run_node onboarding.mjs refuse >"${OUT}/logs/onboarding-refuse.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit stripe "driver=stripe.mjs"
}

# The account and status each of a run's customers is linked to, as
# "n=user:status" in customer order. Read from the database, never from the
# import's own report.
stripe_links_of() {
  sql_ro "SELECT coalesce(string_agg(substring(customer_id from 'cus_sl([0-9])_') || '=' || user_id || ':' || coalesce(subscription_status, ''), ' ' ORDER BY customer_id), '') FROM user_stripe_customers WHERE customer_id LIKE 'cus_sl%_$1'" | tr -d '\n'
}

# The Stripe link import (`stripe-link`), run four times: a dry run, a commit,
# the same commit again, and a commit after the world has moved. The driver
# builds the accounts and the fake subscriptions (stripelink.mjs setup), and
# reads back every request the import made (check).
#
# Subscriptions 1-7 are, in order: the sign-in address in another case; a
# confirmed added address; an unconfirmed added address; the same mailbox at
# another domain; no name of its own, the payer's on a charge; past_due; and
# one whose address moves from Hal to Ivy between the third and fourth runs.
stripe_link_cases() {
  if [[ ! -x "${ROOT}/e2e/artifacts/stripe-link" ]]; then
    record_case "stripe/link/import-is-built" fail \
      "e2e/artifacts/stripe-link is missing; e2e/build.sh installs it beside css-server"
    return 1
  fi
  record_case "stripe/link/import-is-built" ok

  local manifest="${STACK_DIR}/stripelink-manifest.env"
  rm -f "${manifest}"
  run_node stripelink.mjs setup >"${OUT}/logs/stripelink-setup.log" 2>&1 || true
  absorb_driver_cases || true
  if [[ ! -s ${manifest} ]]; then
    record_case "stripe/link/fixtures-were-written" fail "see logs/stripelink-setup.log"
    return 1
  fi
  record_case "stripe/link/fixtures-were-written" ok

  local tag linda vera uma mona pat gus hal ivy
  tag="$(toolpass_manifest "${manifest}" tag)"
  linda="$(toolpass_manifest "${manifest}" linda)"
  vera="$(toolpass_manifest "${manifest}" vera)"
  uma="$(toolpass_manifest "${manifest}" uma)"
  mona="$(toolpass_manifest "${manifest}" mona)"
  pat="$(toolpass_manifest "${manifest}" pat)"
  gus="$(toolpass_manifest "${manifest}" gus)"
  hal="$(toolpass_manifest "${manifest}" hal)"
  ivy="$(toolpass_manifest "${manifest}" ivy)"

  # --- 1. dry run: it reports what it would do and writes nothing ----------
  # Paged two at a time, so the walk past the first page is exercised.
  local logd="${OUT}/logs/stripelink-dry.log"
  run_stripe_link --page-size 2 >"${logd}" 2>&1 || true
  assert_eq "stripe/link/dry-run-reads-every-subscription" 7 "$(toolpass_reported "${logd}" subscriptions)"
  assert_eq "stripe/link/dry-run-would-link-four" 4 "$(toolpass_reported "${logd}" link)"
  assert_eq "stripe/link/dry-run-leaves-three-unmatched" 3 "$(toolpass_reported "${logd}" unmatched)"
  assert_eq "stripe/link/dry-run-says-it-wrote-nothing" 1 \
    "$(awk '/^dry-run: read only, nothing written/ { n++ } END { print n + 0 }' "${logd}")"
  assert_eq "stripe/link/dry-run-wrote-no-link" "" "$(stripe_links_of "${tag}")"

  # What the report says about each, read from its lines.
  assert_eq "stripe/link/report-links-the-sign-in-address-in-any-case" 1 \
    "$(awk -v id="${linda}" '/^sub_sl1_/ { s = 1; next } s && /^  link: / && index($0, id) { n++ } { s = 0 } END { print n + 0 }' "${logd}")"
  assert_eq "stripe/link/report-offers-the-same-mailbox" 1 \
    "$(awk -v id="${mona}" '/^sub_sl4_/ { s = 1; next } /^sub_/ { s = 0 } s && index($0, id) && /same mailbox name/ { n++ } END { print n + 0 }' "${logd}")"
  assert_eq "stripe/link/report-finds-the-payer-name-on-a-charge" 1 \
    "$(awk -v id="${pat}" '/^sub_sl5_/ { s = 1; next } /^sub_/ { s = 0 } s && index($0, id) && /same name/ { n++ } END { print n + 0 }' "${logd}")"
  assert_eq "stripe/link/report-names-the-unclaimed-price" 7 \
    "$(awk -v p="no plan claims price_sl_${tag}]" 'index($0, p) { n++ } END { print n + 0 }' "${logd}")"

  # --- 2. commit: exactly the four, nothing for the other three ------------
  local logc="${OUT}/logs/stripelink-commit.log"
  if run_stripe_link --page-size 2 --commit >"${logc}" 2>&1; then
    record_case "stripe/link/commit-succeeds" ok
  else
    record_case "stripe/link/commit-succeeds" fail "see logs/$(basename "${logc}")"
  fi
  assert_eq "stripe/link/commit-links-exactly-these" \
    "1=${linda}:active 2=${vera}:active 6=${gus}:past_due 7=${hal}:active" "$(stripe_links_of "${tag}")"
  # The unconfirmed address linked nobody, Uma included.
  assert_eq "stripe/link/an-unconfirmed-address-links-nobody" 0 \
    "$(sql_ro "SELECT count(*) FROM user_stripe_customers WHERE user_id = '${uma}'" | tr -d ' ')"
  # A link is all it writes: no ledger entry, no enrollment, for anyone it linked.
  assert_eq "stripe/link/commit-writes-no-ledger-entry" 0 \
    "$(sql_ro "SELECT count(*) FROM membership_ledger WHERE user_id IN ('${linda}', '${vera}', '${gus}', '${hal}')" | tr -d ' ')"
  assert_eq "stripe/link/commit-enrolls-nobody" 0 \
    "$(sql_ro "SELECT count(*) FROM users WHERE membership_next_due_at IS NOT NULL AND id IN ('${linda}', '${vera}', '${gus}', '${hal}')" | tr -d ' ')"

  # --- 3. the same commit again: nothing new -------------------------------
  local logc2="${OUT}/logs/stripelink-commit-again.log"
  run_stripe_link --page-size 2 --commit >"${logc2}" 2>&1 || true
  assert_eq "stripe/link/second-commit-links-none" 0 "$(toolpass_reported "${logc2}" link)"
  assert_eq "stripe/link/second-commit-finds-four-linked" 4 "$(toolpass_reported "${logc2}" already_linked)"
  assert_eq "stripe/link/second-commit-changes-nothing" \
    "1=${linda}:active 2=${vera}:active 6=${gus}:past_due 7=${hal}:active" "$(stripe_links_of "${tag}")"

  # --- 4. the world moves: a status changes, an address changes hands ------
  run_node stripelink.mjs move >"${OUT}/logs/stripelink-move.log" 2>&1 || true
  absorb_driver_cases || true
  local logc3="${OUT}/logs/stripelink-commit-moved.log"
  run_stripe_link --page-size 2 --commit >"${logc3}" 2>&1 || true
  assert_eq "stripe/link/a-changed-status-is-refreshed" 1 "$(toolpass_reported "${logc3}" refresh)"
  assert_eq "stripe/link/a-moved-address-is-reported" 1 "$(toolpass_reported "${logc3}" linked_elsewhere)"
  assert_eq "stripe/link/report-names-both-accounts" 1 \
    "$(awk -v a="${hal}" -v b="${ivy}" '/LINKED ELSEWHERE/ && index($0, a) && index($0, b) { n++ } END { print n + 0 }' "${logc3}")"
  assert_eq "stripe/link/the-status-is-refreshed-and-no-link-moves" \
    "1=${linda}:past_due 2=${vera}:active 6=${gus}:past_due 7=${hal}:active" "$(stripe_links_of "${tag}")"

  # --- what reached Stripe, across all four runs ---------------------------
  run_node stripelink.mjs check 4 >"${OUT}/logs/stripelink-check.log" 2>&1 || true
  absorb_driver_cases || true
}

# Metered pay-per-use tool billing. Drives the server toolguard endpoints
# directly with a metered tool's per-tool key and a funded member: a hold at
# activation, a settle on stop (never negative), per-tool-key enforcement,
# insufficient-balance and membership denials, idempotency, and -- the one the
# owner insisted on -- training gated before any money moves.
stage_toolbilling() {
  cases_begin toolbilling
  stack_paths

  if ! server_ready; then
    record_case "toolbilling/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit toolbilling
    return 1
  fi
  record_case "toolbilling/stack-is-up" ok

  run_node toolbilling.mjs >"${OUT}/logs/toolbilling.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit toolbilling "driver=toolbilling.mjs"
}

# ===========================================================================
# cards -- first-class access-card resolution and the revoked-card fraud signal
# ===========================================================================
# Drives the toolguard tool-on endpoint with a member's card in each lifecycle
# state (active grants; disabled/released deny AND raise `revoked_card_presented`;
# unknown denies quietly). A free, no-training tool isolates card resolution from
# the billing and training gates. Runs against the same stack as toolbilling.
stage_pages() {
  cases_begin pages
  stack_paths

  if ! server_ready; then
    record_case "pages/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit pages
    return 1
  fi
  record_case "pages/stack-is-up" ok

  run_node pages.mjs >"${OUT}/logs/pages.log" 2>&1 || true
  absorb_driver_cases || true

  # --- and the upstream history, replaced under the service (#157) ----------
  # `make_wiki_fixture 2` wipes the fixture and inits a fresh repository, so the
  # checkout css-server cloned at bring-up now faces commits with no ancestor in
  # common with its own. That is a force-push, a squash, a `filter-repo`, or the
  # repository re-created -- and the service could not recover from any of them:
  # it reset to its LOCAL HEAD and retried the identical pull, after which the
  # wiki served zero pages and logged an error on every refresh.
  #
  # Driven here rather than left as a property of running the gate twice. The
  # defect WAS reachable by a second run in one session -- the fixture is rebuilt
  # every time -- which is how it was found, and that is a terrible oracle: it
  # fails on the second run while blaming whatever change happens to be in the
  # tree, and it cannot fail on a fresh session at all. One stage, every run.
  #
  # The fixture is left at generation 2. Nothing after this stage reads the wiki,
  # and a later `up` in the same session rebuilds generation 1 -- which is one
  # more replacement, so the property keeps being exercised rather than reset.
  make_wiki_fixture 2
  run_node pages.mjs replaced >"${OUT}/logs/pages-replaced.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit pages "driver=pages.mjs" "generations=2"
}

# #96: the calendar endpoint's window and the public config's timezone. The
# stack subscribes to no feed, so this stage asserts the wiring and the refusals
# rather than any event; the driver's header says what that leaves uncovered.
stage_calendar() {
  cases_begin calendar
  stack_paths

  if ! server_ready; then
    record_case "calendar/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit calendar
    return 1
  fi
  record_case "calendar/stack-is-up" ok

  run_node calendar.mjs >"${OUT}/logs/calendar.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit calendar "driver=calendar.mjs"
}

stage_cards() {
  cases_begin cards
  stack_paths

  if ! server_ready; then
    record_case "cards/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit cards
    return 1
  fi
  record_case "cards/stack-is-up" ok

  run_node cards.mjs >"${OUT}/logs/cards.log" 2>&1 || true
  absorb_driver_cases || true

  # --- every issued card is sealed, and the plaintext column is gone (#108) ----
  #
  # The stack configures [cards] keys, so the API seals on write. With the
  # plaintext `user_cards.code` column dropped there is no backfill left to run
  # and nothing to re-derive from -- so the assertions move from "the sealed
  # value re-opens to its plaintext" (which needed the plaintext beside it) to
  # "every row the driver just issued carries a blind index, and the column is
  # actually gone". Both come straight from the schema and the rows via sql_ro;
  # that a swipe then resolves a sealed card is what cards.mjs already proves.
  local card_total unsealed plaintext_col
  card_total="$(sql_ro "SELECT count(*) FROM user_cards" | tr -d ' ')"
  unsealed="$(sql_ro "SELECT count(*) FROM user_cards WHERE code_bidx IS NULL" | tr -d ' ')"
  plaintext_col="$(sql_ro "SELECT count(*) FROM information_schema.columns WHERE table_name = 'user_cards' AND column_name = 'code'" | tr -d ' ')"

  # Anti-vacuity: the driver issues several cards, so zero means an earlier step
  # did not run and every assertion below would pass over an empty set.
  if [[ ${card_total} -gt 0 ]]; then
    record_case "cards/cards-exist-to-check" ok
  else
    record_case "cards/cards-exist-to-check" fail \
      "no rows in user_cards, so the sealing assertions cover nothing"
  fi

  if [[ ${card_total} -gt 0 ]] && [[ ${unsealed} -eq 0 ]]; then
    record_case "cards/every-card-is-sealed" ok
  else
    record_case "cards/every-card-is-sealed" fail \
      "${unsealed} of ${card_total} card(s) have a NULL blind index; the API must seal on write"
  fi

  # The whole point of #108: the last plaintext copy is gone from the schema, so
  # it is gone from every future database backup.
  if [[ ${plaintext_col} -eq 0 ]]; then
    record_case "cards/plaintext-column-is-dropped" ok
  else
    record_case "cards/plaintext-column-is-dropped" fail \
      "user_cards.code still exists; the #108 drop migration did not run"
  fi

  collect_server_log
  emit_junit cards "driver=cards.mjs"
}

# ===========================================================================
# waivers -- training-waiver access model and the requires_training gate (#36)
# ===========================================================================
# Drives tool-on to prove the shared rule: a requires_training tool with no
# steps denies without a waiver, a granted waiver opens it, revoking re-closes
# it, and a non-gated tool stays open. Runs against the same stack as cards.
# #118: merging one member record into another. After cards so a card issued
# to the absorbed account is something the merge has to carry across, and
# after stripe so the membership ledger is live.
stage_merge() {
  cases_begin merge
  stack_paths

  if ! server_ready; then
    record_case "merge/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit merge
    return 1
  fi
  record_case "merge/stack-is-up" ok

  run_node merge.mjs >"${OUT}/logs/merge.log" 2>&1 || true
  absorb_driver_cases || true

  # Database-side, because every endpoint would answer "not found" for the
  # absorbed id whether the row was deleted or merely hidden. The merge ledger
  # names every absorbed id; none of them may still be a user.
  local merges lingering
  merges="$(sql_ro "SELECT count(*) FROM user_merges" | tr -d ' ')"
  if [[ ${merges} =~ ^[0-9]+$ ]] && ((merges >= 1)); then
    record_case "merge/ledger-records-the-merge" ok
  else
    record_case "merge/ledger-records-the-merge" fail "user_merges has ${merges} row(s); the driver's merge left no record"
  fi
  lingering="$(sql_ro "SELECT count(*) FROM users u WHERE EXISTS (SELECT 1 FROM user_merges m WHERE m.absorbed_id = u.id)" | tr -d ' ')"
  if [[ ${lingering} == "0" ]]; then
    record_case "merge/absorbed-rows-are-gone" ok
  else
    record_case "merge/absorbed-rows-are-gone" fail "${lingering} absorbed user(s) still exist after their merge"
  fi

  collect_server_log
  emit_junit merge "driver=merge.mjs"
}

# #87: the alert feed over the audit log. After merge (which creates accounts
# this stage can log in as) and before waivers.
stage_alerts() {
  cases_begin alerts
  stack_paths

  if ! server_ready; then
    record_case "alerts/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit alerts
    return 1
  fi
  record_case "alerts/stack-is-up" ok

  run_node alerts.mjs >"${OUT}/logs/alerts.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit alerts "driver=alerts.mjs"
}

stage_waivers() {
  cases_begin waivers
  stack_paths

  if ! server_ready; then
    record_case "waivers/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit waivers
    return 1
  fi
  record_case "waivers/stack-is-up" ok

  run_node waivers.mjs >"${OUT}/logs/waivers.log" 2>&1 || true
  absorb_driver_cases || true

  # #295: the space's own course (spacecourse.mjs). The database is the second
  # oracle: the driver's two space steps belong to no tool, and the constraint
  # tying course to tool is in place, so no step can be both or neither.
  run_node spacecourse.mjs >"${OUT}/logs/spacecourse.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "waivers/space-steps-belong-to-no-tool" "2 0" \
    "$(sql_ro "SELECT count(*) || ' ' || count(tool_id) FROM training_steps WHERE course = 'space'" | tr -d '\n')"
  assert_eq "waivers/course-and-tool-are-tied-by-the-database" "1" \
    "$(sql_ro "SELECT count(*) FROM pg_constraint WHERE conname = 'training_steps_course_matches_tool' AND pg_get_constraintdef(oid) LIKE '%course%tool%tool_id IS NOT NULL%'" | tr -d ' ')"

  collect_server_log
  emit_junit waivers "driver=waivers.mjs spacecourse.mjs"
}

# ===========================================================================
# roles -- role gating (403). The complement to the contract tier's 401 matrix
# (#54): a fully authenticated but low-privilege account must be refused by
# every Admin/Staff route, and an admin must pass the same gate. Iterates the
# endpoint corpus; needs the live stack.
stage_roles() {
  cases_begin roles
  stack_paths

  if ! server_ready; then
    record_case "roles/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit roles
    return 1
  fi
  record_case "roles/stack-is-up" ok

  run_node roles.mjs >"${OUT}/logs/roles.log" 2>&1 || true
  absorb_driver_cases || true

  # #301, from the table side. The seeded tiers carry the flag, levels spread
  # by ten (the migration's work, read back from the database rather than
  # from its text, which checks/rbac_seed_reproduces_the_ladder does).
  assert_eq "roles/seeded-tiers-in-the-table" \
    "guest:10:true,historical:20:true,active:30:true,staff:40:true,admin:50:true" \
    "$(sql_ro "SELECT string_agg(name || ':' || level || ':' || is_tier, ',' ORDER BY level) FROM roles WHERE is_system" | tr -d ' ')"
  # The member the driver moved onto a new tier and back holds exactly one
  # tier, and it is active -- in particular not `active` beside the `guest`
  # they signed up with. Per moved member (a reused stack holds one per run),
  # so the oracle reads every one and counts those that do not hold exactly
  # `active`.
  #
  # What this does NOT prove: that the new tier itself was cleared. The driver
  # deletes that tier before this runs, which cascades its assignments away, so
  # a member wrongly left holding it looks clean here. The driver asserts that
  # through the API before its cleanup (roles/moving-a-member-clears-the-tier-they-left).
  local moved wrong
  moved="$(sql_ro "SELECT count(*) FROM users WHERE username LIKE 'e2e_tiermove_%'" | tr -d ' ')"
  wrong="$(sql_ro "SELECT count(*) FROM users u WHERE u.username LIKE 'e2e_tiermove_%' AND (SELECT string_agg(r.name, ',') FROM user_roles ur JOIN roles r ON r.id = ur.role_id WHERE ur.user_id = u.id AND r.is_tier) IS DISTINCT FROM 'active'" | tr -d ' ')"
  if [ "${moved:-0}" -ge 1 ]; then
    record_case "roles/a-member-was-moved" ok
  else
    record_case "roles/a-member-was-moved" fail "no e2e_tiermove_ account: the driver never reached the move"
  fi
  assert_eq "roles/a-moved-member-holds-one-tier" "0" "${wrong}"

  collect_server_log
  emit_junit roles "driver=roles.mjs"
}

stage_circuits() {
  cases_begin circuits
  stack_paths

  if ! server_ready; then
    record_case "circuits/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit circuits
    return 1
  fi
  record_case "circuits/stack-is-up" ok

  run_node circuits.mjs >"${OUT}/logs/circuits.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit circuits "driver=circuits.mjs"
}

# #120 (#135): the browser session rides an httpOnly cookie. Proves login installs
# a hardened cookie, that the cookie alone authenticates /auth/me, and that logout
# expires it. The Bearer path every other stage uses is unaffected.
stage_cookie() {
  cases_begin cookie
  stack_paths

  if ! server_ready; then
    record_case "cookie/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit cookie
    return 1
  fi
  record_case "cookie/stack-is-up" ok

  run_node cookie.mjs >"${OUT}/logs/cookie.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit cookie "driver=cookie.mjs"
}

# ===========================================================================
# doors -- door access policy (#101, folding #140)
# ===========================================================================
# The first behavioural oracle door policy has ever had. Until this stage, the
# door module was switched OFF in stack-config.toml, so the only three handlers
# that reach the access engine answered 403 and `DoorService::evaluate` /
# `access_engine::may` were unreached at every tier -- while door CRUD and rule
# authoring, which are not gated, worked and looked healthy.
#
# It drives the real handler, database and rule loader: a rule-less door refuses
# (doors are Restricted), an allow rule grants, a deny rule beats that allow,
# removing the deny restores it, a role rule gates by tier in both directions, a
# disabled door refuses regardless of its rules, the check-in throttle refuses a
# flood, and every decision lands in the access-event log with its reason.
#
# Deny-beats-allow is the point: `contracts/door_rules.json` asserted it of the
# pure engine and nothing asserted it end-to-end.
#
# It asserts nothing about a strike opening -- these doors have no edge device,
# so a grant is logged and published to nobody. The decision is the claim.
stage_doors() {
  cases_begin doors
  stack_paths

  if ! server_ready; then
    record_case "doors/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit doors
    return 1
  fi
  record_case "doors/stack-is-up" ok

  run_node doors.mjs >"${OUT}/logs/doors.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit doors "driver=doors.mjs"
}

# ===========================================================================
# resources -- the resource path: one vocabulary for a badge at anything (#182)
# ===========================================================================
# `POST /api/resources/{id}/scan`, `/stop` and `/usage` are the one device
# vocabulary a tool and a door share; tool-on / tool-off / tool-log are aliases
# of them for one release. The driver proves the path for BOTH kinds and across
# the alias boundary: a tool's scan opens the session tool-on opens and the two
# names close each other's sessions; a door's scan runs the door's own policy
# and a yes carries the pulse of its `strike` binding (the site default for a
# door with none); every presentation at the door is in its access-event log;
# a device bound to one resource is 401 at another.
#
# It asserts nothing about a latch moving: the pulse is in the reply.
stage_resources() {
  cases_begin resources
  stack_paths

  if ! server_ready; then
    record_case "resources/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit resources
    return 1
  fi
  record_case "resources/stack-is-up" ok

  run_node resources.mjs >"${OUT}/logs/resources.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit resources "driver=resources.mjs"
}

# ===========================================================================
# oidc -- CS:S as an OpenID Connect provider (#225)
# ===========================================================================
# The whole sign-in an app drives, against a real stack: discovery, the JWKS,
# authorize with PKCE, the consent step, the code exchanged for tokens (the ID
# token verified by the driver with Node's own crypto against the published
# keys), userinfo, refresh rotation, client credentials and logout; every
# refusal #225 names; key rotation; and `sub` through an email change and a
# merge. Needs `[oidc] enabled = true`, which e2e/stack-config.toml sets, with a
# five-second code lifetime so an expired code can be shown.
stage_oidc() {
  cases_begin oidc
  stack_paths

  if ! server_ready; then
    record_case "oidc/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit oidc
    return 1
  fi
  record_case "oidc/stack-is-up" ok

  run_node oidc.mjs >"${OUT}/logs/oidc.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit oidc "driver=oidc.mjs"
}

# ===========================================================================
# notify -- the notification relay (#226)
# ===========================================================================
# An app messages a member through CS:S on its own app token, and what reaches
# the member's inbox -- read from the SMTP sink -- follows their choices: high
# urgency before they choose, a kind they opted into, nothing from an app they
# switched off. The app's answer is the same in every case. Dedupe, the rate
# limit (six an hour per member in e2e/stack-config.toml) and the audit record
# are asserted too.
stage_notify() {
  cases_begin notify
  stack_paths

  if ! server_ready; then
    record_case "notify/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit notify
    return 1
  fi
  record_case "notify/stack-is-up" ok

  run_node notify.mjs >"${OUT}/logs/notify.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit notify "driver=notify.mjs"
}

# ===========================================================================
# visitors -- the documents visitors agree to at the visitor kiosk (#256)
# ===========================================================================
# Each change of wording is a new, immutable version; the public read serves
# the current ones; deleting a version's author leaves it unchanged. The
# driver says what it proves and what it does not. Here: the immutability
# trigger is in the database, attached before UPDATE and DELETE, read from the
# catalog -- its refusal cannot be exercised, as this suite never writes SQL.
stage_visitors() {
  cases_begin visitors
  stack_paths

  if ! server_ready; then
    record_case "visitors/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit visitors
    return 1
  fi
  record_case "visitors/stack-is-up" ok

  # tgtype: 1 ROW, 2 BEFORE, 8 DELETE, 16 UPDATE -- so 27 is BEFORE UPDATE OR
  # DELETE FOR EACH ROW, and nothing else.
  assert_eq "visitors/immutability-trigger-attached" "27" \
    "$(sql_ro "SELECT tgtype FROM pg_trigger WHERE tgname = 'visitor_document_versions_immutable' AND tgrelid = 'visitor_document_versions'::regclass AND tgenabled = 'O'" | tr -d ' ')"

  run_node visitors.mjs >"${OUT}/logs/visitors.log" 2>&1 || true
  absorb_driver_cases || true

  # --- what part 2 stored, read back read-only -----------------------------
  # Each anti-vacuity count first: a comparison over no rows passes.
  local agreements mismatched sealed leaked
  agreements="$(sql_ro "SELECT count(*) FROM visit_agreements" | tr -d ' ')"
  if [[ ${agreements:-0} -lt 2 ]]; then
    record_case "visitors/agreements-recorded" fail "only ${agreements:-0} agreements stored; the driver's visits did not land"
  else
    record_case "visitors/agreements-recorded" ok
  fi
  mismatched="$(sql_ro "SELECT count(*) FROM visit_agreements a JOIN visitor_document_versions v ON v.id = a.version_id WHERE a.sha256 <> v.sha256 OR a.document_id <> v.document_id" | tr -d ' ')"
  assert_eq "visitors/agreements-carry-their-versions-digests" "0" "${mismatched}"
  sealed="$(sql_ro "SELECT count(*) FROM visit_media WHERE kind = 'signature' AND length(sealed) > 28" | tr -d ' ')"
  if [[ ${sealed:-0} -lt 2 ]]; then
    record_case "visitors/signatures-stored" fail "only ${sealed:-0} sealed signatures stored"
  else
    record_case "visitors/signatures-stored" ok
  fi
  # The driver asserts the marker is in the PNG it sent; here, it is in no
  # stored byte.
  leaked="$(sql_ro "SELECT count(*) FROM visit_media WHERE position(convert_to('e2e-signature-marker-', 'UTF8') IN sealed) > 0" | tr -d ' ')"
  assert_eq "visitors/signatures-stored-sealed" "0" "${leaked}"
  # Part 3: the photo taken is stored, sealed the same way, and the visit
  # whose camera was refused says so and keeps no photo.
  assert_eq "visitors/photo-stored" "1" \
    "$(sql_ro "SELECT count(*) FROM visit_media m JOIN visits v ON v.id = m.visit_id WHERE m.kind = 'photo' AND v.photo_status = 'taken' AND v.visitor_name LIKE 'E2E Photographed %'" | tr -d ' ')"
  assert_eq "visitors/photos-stored-sealed" "0" \
    "$(sql_ro "SELECT count(*) FROM visit_media WHERE position(convert_to('e2e-photo-marker-', 'UTF8') IN sealed) > 0" | tr -d ' ')"
  assert_eq "visitors/camera-refused-recorded-without-a-photo" "denied|0" \
    "$(sql_ro "SELECT v.photo_status || '|' || count(m.visit_id) FROM visits v LEFT JOIN visit_media m ON m.visit_id = v.id AND m.kind = 'photo' WHERE v.visitor_name LIKE 'E2E Camera Refused %' GROUP BY v.photo_status" | tr -d ' ')"

  assert_eq "visitors/minor-signed-for-by-a-guardian" "1" \
    "$(sql_ro "SELECT count(*) FROM visits WHERE minor AND guardian_name = 'E2E Guardian' AND visitor_name LIKE 'E2E Minor %'" | tr -d ' ')"

  # Part 5: the retention sweep removes most of what the checks above read,
  # so it runs after every one of them, last, as a second driver.
  run_node visitors-sweep.mjs >"${OUT}/logs/visitors-sweep.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "visitors/tombstones-carry-no-name" "visit_id,kiosk_id,visited_at,removed_at,reason" \
    "$(sql_ro "SELECT string_agg(column_name, ',' ORDER BY ordinal_position) FROM information_schema.columns WHERE table_name = 'visit_tombstones'" | tr -d ' ')"

  # #296: members sign documents from the same pool (signing.mjs), after the
  # sweep so nothing above reads what it adds. The database is the second
  # oracle: the signatures carry their versions' digests, and the trigger that
  # refuses an edit to one is attached before UPDATE and DELETE (27, as above).
  run_node signing.mjs >"${OUT}/logs/signing.log" 2>&1 || true
  absorb_driver_cases || true
  local signatures unmatched
  signatures="$(sql_ro "SELECT count(*) FROM member_signatures" | tr -d ' ')"
  if [[ ${signatures:-0} -lt 2 ]]; then
    record_case "visitors/member-signatures-recorded" fail "only ${signatures:-0} signatures stored; the driver's signing did not land"
  else
    record_case "visitors/member-signatures-recorded" ok
  fi
  unmatched="$(sql_ro "SELECT count(*) FROM member_signatures s JOIN visitor_document_versions v ON v.id = s.version_id WHERE s.sha256 <> v.sha256 OR s.document_id <> v.document_id" | tr -d ' ')"
  assert_eq "visitors/member-signatures-carry-their-versions-digests" "0" "${unmatched}"
  assert_eq "visitors/member-signature-trigger-attached" "27" \
    "$(sql_ro "SELECT tgtype FROM pg_trigger WHERE tgname = 'member_signatures_immutable' AND tgrelid = 'member_signatures'::regclass AND tgenabled = 'O'" | tr -d ' ')"

  # #297: the onboarding gate, switched on against the course the drivers
  # above made (onboarding.mjs main), and off again. The database is the
  # second oracle: switching it off released everyone it held, so nobody is
  # left at its tier, and the config the later stages read is as shipped.
  run_node onboarding.mjs main >"${OUT}/logs/onboarding-main.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "visitors/onboarding-switched-off-holds-nobody" "0" \
    "$(sql_ro "SELECT count(*) FROM user_roles ur JOIN roles r ON r.id = ur.role_id WHERE r.name LIKE 'onboarding-main-%'" | tr -d ' ')"
  # #298: and nobody is left on the reminder list -- a release ends the hold.
  assert_eq "visitors/onboarding-switched-off-reminds-nobody" "0" \
    "$(sql_ro "SELECT count(*) FROM onboarding_reminders" | tr -d ' ')"
  assert_eq "visitors/onboarding-config-restored" "onboarding_required = false" \
    "$(grep -m1 '^onboarding_required = ' "${STACK_DIR}/config.toml")"

  # #299: the launch for existing members. The dry run first, alone, so the
  # database can say it wrote nothing; then the launch itself. Afterwards
  # nobody holds the launch's tier: switching off released them.
  run_node onboarding.mjs grace-dry >"${OUT}/logs/onboarding-grace-dry.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "visitors/onboarding-dry-run-writes-no-grace" "0" \
    "$(sql_ro "SELECT count(*) FROM onboarding_grace" | tr -d ' ')"
  run_node onboarding.mjs grace >"${OUT}/logs/onboarding-grace.log" 2>&1 || true
  absorb_driver_cases || true
  assert_eq "visitors/onboarding-launch-recorded-its-graces" "t" \
    "$(sql_ro "SELECT count(*) >= 3 FROM onboarding_grace" | tr -d ' ')"
  assert_eq "visitors/onboarding-grace-switched-off-holds-nobody" "0" \
    "$(sql_ro "SELECT count(*) FROM user_roles ur JOIN roles r ON r.id = ur.role_id WHERE r.name LIKE 'onboarding-grace-%'" | tr -d ' ')"

  collect_server_log
  emit_junit visitors "driver=visitors.mjs signing.mjs onboarding.mjs"
}

# ===========================================================================
# toolmodules -- tool module bindings and safety interlocks (#83)
# ===========================================================================
# The reader, the power controller and the safety sensor are separate devices
# bound to a tool in a role, and the interlocks that gate or cut it are data.
# This stage exercises that authoring surface against a real stack: the device
# capability roles register, the vocabularies are refused at the API rather than
# by a column CHECK, an interlock cannot cite a sensor belonging to another tool,
# and the snapshot the edge coordinates from reflects exactly what was authored
# (a disabled rule is not shipped).
#
# It asserts nothing about hardware being switched. The coordinator that acts on
# this snapshot, and the lease that makes it fail safe, are a later increment;
# the firmware tier is outside this repository entirely.
stage_toolmodules() {
  cases_begin toolmodules
  stack_paths

  if ! server_ready; then
    record_case "toolmodules/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit toolmodules
    return 1
  fi
  record_case "toolmodules/stack-is-up" ok

  run_node toolmodules.mjs >"${OUT}/logs/toolmodules.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit toolmodules "driver=toolmodules.mjs"
}

# ===========================================================================
# bypass -- tool bypass detection (#84)
# ===========================================================================
# The liveness sweep notices a bound module that is not reporting and records it
# ONCE. The "once" is the design: nothing prunes audit_logs, so a detector that
# logged a level rather than a transition would write a row per sweep forever.
# The driver lets several sweeps run and asserts the count did not move.
#
# It asserts nothing about anything actually being bypassed -- a device that has
# never sent a heartbeat is silent for an innocent reason, and the detector
# cannot tell that from a module pulled off the wall. That limit is stated in
# the event itself rather than hidden.
stage_bypass() {
  cases_begin bypass
  stack_paths

  if ! server_ready; then
    record_case "bypass/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit bypass
    return 1
  fi
  record_case "bypass/stack-is-up" ok

  run_node bypass.mjs >"${OUT}/logs/bypass.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit bypass "driver=bypass.mjs"
}

# ===========================================================================
# mqttloss -- the HTTP server is not coupled to the MQTT broker
# ===========================================================================
# The only tier that can answer "does the web server survive losing the
# broker?". `MqttService::start` used to consume through paho's synchronous
# receiver and block a tokio worker on recv(); when the broker went away the
# runtime starved and axum stopped calling accept(). The process stayed up and
# the port stayed open, so every cheaper signal -- container health, a liveness
# probe on the process, the log -- said the service was fine while it served
# nothing.
#
# A source-level check pins the construct (checks/tests/
# mqtt_never_blocks_the_runtime.rs). It cannot see the behaviour, and it would
# not notice a *different* construct reintroducing the same outage: a blocking
# database call, a std::sync::Mutex held across an await. That is this stage's
# question.
#
# The broker is taken away and given back here rather than in the driver
# because owning the stack is this script's job. The driver owns the API work
# and applies the invariants (journeys/mqtt-invariants.mjs), which
# journeys/mqtt-selftest.mjs proves actually fire.
stage_mqttloss() {
  cases_begin mqttloss
  stack_paths

  if ! server_ready; then
    record_case "mqttloss/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit mqttloss
    return 1
  fi
  record_case "mqttloss/stack-is-up" ok

  if tcp_open "${MQTT_PORT}"; then
    record_case "mqttloss/broker-is-up" ok
  else
    record_case "mqttloss/broker-is-up" fail "nothing is listening on ${MQTT_PORT}"
    emit_junit mqttloss
    return 1
  fi

  # The observable is "the server handled a heartbeat for THIS id", read out of
  # its own log, and not "a device row changed".
  #
  # A registered device would be the stronger signal, and it is unavailable
  # here: this cluster is LATIN1 on purpose -- the suite starts hostile -- and a
  # device invite code is eight astral-plane emoji, so registration cannot
  # succeed at all. Keying on an id nobody registered costs the device-row
  # assertion and buys the stage running on the default profile rather than only
  # under `--profile utf8`. An unknown id still proves delivery: the server can
  # only log "Device not found" for it if the message reached the handler.
  local before_id after_id
  before_id="$(gen_uuid)"
  after_id="$(gen_uuid)"

  local log="${OUT}/logs/css-server.log"
  local observed="${STACK_DIR}/mqttloss-observed.json"

  # Phase 1: the PRECONDITION, asserted before the outage rather than after it.
  # Without this a post-outage silence could mean "never worked" and would be
  # read as "broke during the outage" -- a failure presenting several inferences
  # away from its cause.
  if ! mqtt_pub "${MQTT_NAMESPACE}/devices/${before_id}/heartbeat" '{}'; then
    record_case "mqttloss/heartbeat-published-before-outage" fail "mqtt_pub failed with the broker up"
    emit_junit mqttloss
    return 1
  fi
  record_case "mqttloss/heartbeat-published-before-outage" ok

  local before_seen=false
  if wait_for "the pre-outage heartbeat to be handled" 30 server_logged "${log}" "${before_id}"; then
    before_seen=true
    record_case "mqttloss/heartbeat-handled-before-outage" ok
  else
    record_case "mqttloss/heartbeat-handled-before-outage" fail \
      "the server never logged handling ${before_id}; it is not consuming at all, so the assertions below would prove nothing"
  fi

  # Phase 2: take the broker away, and prove it went. A broker that never
  # stopped would make everything below pass for the wrong reason -- the trap
  # stage_restart guards with server_stopped.
  stop_mosquitto
  if wait_for "mosquitto to stop" 30 broker_stopped; then
    record_case "mqttloss/broker-stopped" ok
  else
    record_case "mqttloss/broker-stopped" fail "still listening on ${MQTT_PORT} after 30s; the outage never happened"
    start_mosquitto
    collect_server_log
    emit_junit mqttloss
    return 1
  fi

  # Sample the HTTP surface across the outage. Time has to pass: a server that
  # hangs takes a moment to stop accepting, and an absence asserted instantly is
  # not an absence. 000 is curl for "no response at all", which is precisely the
  # symptom -- the connection sat in the accept queue until the timeout.
  local samples="${STACK_DIR}/mqtt-samples.json"
  local code first=1
  : >"${samples}"
  printf '[' >>"${samples}"
  for _ in $(seq 1 20); do
    code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 3 \
      "http://127.0.0.1:${SERVER_PORT}/status" 2>/dev/null || echo 000)"
    code=$((10#${code}))
    [[ ${first} -eq 1 ]] || printf ',' >>"${samples}"
    first=0
    printf '{"atMs":%s,"code":%s}' "$(($(date +%s) * 1000))" "${code}" >>"${samples}"
    sleep 1
  done
  printf ']' >>"${samples}"

  # Phase 3: give the broker back.
  start_mosquitto
  if wait_for "mosquitto" 30 tcp_open "${MQTT_PORT}"; then
    record_case "mqttloss/broker-restarted" ok
  else
    record_case "mqttloss/broker-restarted" fail "broker did not come back on ${MQTT_PORT}"
    collect_server_log
    emit_junit mqttloss
    return 1
  fi

  # Republish until it is handled, or until we have waited longer than paho's
  # reconnect backoff can explain. The reconnect is asynchronous and the client
  # may not have re-subscribed at the instant the port opened; a message
  # published into that gap is simply gone, so a single publish would make this
  # a race rather than a test. Retrying is not weakening the assertion -- what
  # is asserted is unchanged: a message published after the reconnect has to be
  # received.
  local after_seen=false
  local waited=0
  while [[ ${waited} -lt 90 ]]; do
    mqtt_pub "${MQTT_NAMESPACE}/devices/${after_id}/heartbeat" '{}' || true
    sleep 5
    waited=$((waited + 5))
    if server_logged "${log}" "${after_id}"; then
      after_seen=true
      break
    fi
  done
  if [[ ${after_seen} == true ]]; then
    record_case "mqttloss/heartbeat-handled-after-reconnect" ok
  else
    record_case "mqttloss/heartbeat-handled-after-reconnect" fail \
      "the server never logged handling ${after_id} within 90s of the broker returning"
  fi

  printf '{"samples":%s,"beforeSeen":%s,"afterSeen":%s}' \
    "$(cat "${samples}")" "${before_seen}" "${after_seen}" >"${observed}"

  run_node mqttloss.mjs >"${OUT}/logs/mqttloss.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit mqttloss "driver=mqttloss.mjs"
}

broker_stopped() { ! tcp_open "${MQTT_PORT}"; }

# Has the server logged anything mentioning this id? `collect_server_log` is
# called first because under container provisioning the log only reaches the
# file when it is pulled.
server_logged() {
  local log="$1" needle="$2"
  collect_server_log
  grep -q -- "${needle}" "${log}" 2>/dev/null
}

# A v4-shaped UUID, because the server parses the id out of the topic and a
# string that does not parse never reaches the handler that logs it.
gen_uuid() {
  local h
  if [[ -r /proc/sys/kernel/random/uuid ]]; then
    cat /proc/sys/kernel/random/uuid
  elif command -v uuidgen >/dev/null 2>&1; then
    uuidgen | tr '[:upper:]' '[:lower:]'
  else
    h="$(od -An -tx1 -N16 /dev/urandom | tr -d ' \n')"
    printf '%s-%s-4%s-8%s-%s\n' "${h:0:8}" "${h:8:4}" "${h:13:3}" "${h:17:3}" "${h:20:12}"
  fi
}

stage_fuzz() {
  cases_begin fuzz
  stack_paths

  if ! server_ready; then
    record_case "fuzz/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit fuzz
    return 1
  fi
  record_case "fuzz/stack-is-up" ok

  run_node fuzz.mjs >"${OUT}/logs/fuzz.log" 2>&1 || true
  absorb_driver_cases || true

  # The seed lands in the JUnit properties as well as in a case, because CI
  # renders properties beside the failures and a finding whose seed is three
  # screens away in a log is a finding nobody replays.
  local seed
  seed="$(awk '/^fuzz seed:/ {print $3; exit}' "${OUT}/logs/fuzz.log" 2>/dev/null || true)"
  echo "${seed}" >"${STACK_DIR}/fuzz-seed.txt"

  collect_server_log
  emit_junit fuzz "seed=${seed:-unknown}" \
    "iterations=${CSS_FUZZ_ITERATIONS:-400}"
}

# ===========================================================================
# concurrency -- Tier 8
# ===========================================================================
# Two races this codebase is known to have, each asserted on the resource
# rather than on the response tally, and each paired with a sequential sibling
# so that a failure to reproduce is distinguishable from a broken setup.
stage_concurrency() {
  cases_begin concurrency
  stack_paths

  if ! server_ready; then
    record_case "concurrency/stack-is-up" fail "css-server is not answering"
    emit_junit concurrency
    return 1
  fi
  record_case "concurrency/stack-is-up" ok

  run_node concurrency.mjs >"${OUT}/logs/concurrency.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit concurrency \
    "fanout=${CSS_RACE_FANOUT:-8}" "rounds=${CSS_RACE_ROUNDS:-3}"
}
# ===========================================================================
# They are outside `api_routes()`, so the Tier 4 matrix cannot see them at all:
# it builds its router from `api::api_routes()` and would report full coverage
# of a surface that is missing both. This is the only tier that reaches them.
# Tier 9: simulated users.
#
# The oracle for this tier -- six invariants over the accumulated world, with a
# 20-case self-test that feeds each of them what a broken server would send --
# was written first and had nothing to judge until now. This stage is what gives
# it a world.
#
# It runs after `concurrency` and before `health` on purpose: it leaves a large
# accumulated history behind, and `health` asserting the server still serves
# every basic route afterwards is worth more than it asserting so against a
# nearly-empty database.
stage_journeys() {
  cases_begin journeys
  stack_paths

  if ! tcp_open "${SERVER_PORT}"; then
    record_case "journeys/stack-is-up" fail "css-server is not answering"
    emit_junit journeys
    return 1
  fi
  record_case "journeys/stack-is-up" ok

  # Timed (#180): this stage is the battery's wall clock, because its fuzzer
  # drives tool-on/off and each used to wait for a whole-site fan-out --
  # 25 and 54 minutes in the two batteries before the fix. Recorded, not
  # thresholded: it also scales with the iteration count and the guest.
  local journeys_started
  journeys_started=$(date +%s)
  if run_node journeys.mjs; then :; else
    log "journeys driver exited non-zero; its cases are recorded below"
  fi
  absorb_driver_cases
  record_case "journeys/wall-clock-seconds" ok "$(($(date +%s) - journeys_started))"

  emit_junit journeys "seed=${CSS_JOURNEY_SEED:-random}" \
    "iterations=${CSS_JOURNEY_ITERATIONS:-200}"
}

# The cmi5 end-to-end journey: import a package, bind an AU to a training
# step, launch it as a learner, drive the embedded LRS, and prove a valid
# pass grants tool access while a forged statement does not. Needs cmi5
# enabled in stack-config.toml.
stage_cmi5() {
  cases_begin cmi5
  stack_paths

  if ! tcp_open "${SERVER_PORT}"; then
    record_case "cmi5/stack-is-up" fail "css-server is not answering"
    emit_junit cmi5
    return 1
  fi
  record_case "cmi5/stack-is-up" ok

  if run_node cmi5.mjs; then :; else
    log "cmi5 driver exited non-zero; its cases are recorded below"
  fi
  absorb_driver_cases

  emit_junit cmi5
}

stage_health() {
  cases_begin health
  stack_paths

  assert_eq "health/status-200" "200" "$(http_status /status)"

  # /metrics comes from dr-metrix, which lives entirely in the bin shim. Its
  # absence would mean the release binary was built without the metrics wiring
  # -- invisible to every other tier, since no library test can reach it.
  #
  # #120 (#139): /metrics is on its own loopback listener (METRICS_PORT), NOT on
  # the public SERVER_PORT. Scraping it on METRICS_PORT is the first oracle that
  # the separate listener is up; the SERVER_PORT probe below is the second, that
  # metrics have actually LEFT the public surface -- either alone would pass a
  # regression that re-exposed them or that never split the listener.
  assert_eq "health/metrics-200" "200" "$(http_status /metrics "${METRICS_PORT}")"
  if http_head /metrics "${METRICS_PORT}" | grep -q '^# HELP'; then
    record_case "health/metrics-is-prometheus-text" ok
  else
    record_case "health/metrics-is-prometheus-text" fail \
      "no '# HELP' line; the endpoint answered but not with an exposition format"
  fi
  # The public listener must NOT serve /metrics anymore. The main Router has no
  # /metrics route, so the SPA fallback answers -- 200 with index.html, never the
  # exposition format. Assert both: a non-metrics status AND no '# HELP', so a
  # fallback that happened to 200 cannot be mistaken for the metrics endpoint.
  if http_head /metrics "${SERVER_PORT}" | grep -q '^# HELP'; then
    record_case "health/metrics-off-public-listener" fail \
      "the public listener on ${SERVER_PORT} still serves the Prometheus exposition format"
  else
    record_case "health/metrics-off-public-listener" ok
  fi

  # The SPA fallback. `not_found_service` serves index.html for any unmatched
  # path, which is what makes client-side routing work -- and a missing bundle
  # turns the whole UI into 404s while every API assertion still passes.
  # Three probes at different depths, because "the SPA fallback is broken" is
  # three different faults and one number cannot tell them apart:
  #
  #   /                    the bundle is where the server was told it is
  #   /tools               a real client-side route, one segment deep
  #   /door/{id}/checkin   the QR flow -- three segments, and the one that
  #                        arrives as a cold deep link from a phone camera,
  #                        which is the case nobody tests by hand because
  #                        clicking through the app never produces it
  #
  # A run where the first two pass and the third does not is a real defect and
  # it is the highest-consequence route in the product.
  assert_eq "health/root-serves-the-app" "200" "$(http_status /)"
  assert_eq "health/spa-route-one-level" "200" "$(http_status /tools)"
  assert_eq "health/spa-route-deep-link" "200" \
    "$(http_status /door/00000000-0000-4000-8000-000000000001/checkin)"

  # But not for /api. A fallback that swallowed unknown API paths would turn
  # every typo in the frontend into a silent 200 serving HTML, and the Tier 4
  # matrix's assert_ne 404 would be measuring the wrong thing.
  local api_unknown
  api_unknown="$(http_status /api/definitely-not-a-route)"
  if [[ ${api_unknown} == "404" || ${api_unknown} == "405" ]]; then
    record_case "health/unknown-api-path-is-not-the-spa" ok
  else
    record_case "health/unknown-api-path-is-not-the-spa" fail \
      "expected 404/405, got ${api_unknown}: the SPA fallback is swallowing API paths"
  fi

  emit_junit health
}

# ===========================================================================
# lease -- the module lease coordinator (#83)
# ===========================================================================
# The only tier that can see whether the interlock engine is connected to
# anything. Its decisions were unit-tested to death and delivered nowhere: every
# caller of `tick()` was a test, so the engine evaluated nothing in production
# and no lease was ever issued. A unit suite cannot notice that it is the sole
# caller, and the more thorough it is the more reassuring the silence.
#
# So this runs a registered edge against the real broker and watches three
# windows: refusals arrive for a module that has never reported, grants arrive
# once it has, and nothing arrives at all once the edge is stopped. The third is
# the design -- permission lapses by silence, not by a message -- and it is
# asserted last, after the first has proven leases were flowing, so an empty
# window means withdrawal rather than "this never worked".
#
# #182: the ROOM rides here too -- a door with this edge as coordinator, a latch
# box, a power binding and an until_stopped profile, plus a momentary front
# door -- driven through the same scan topic as the tool and asserted by the
# same driver (its R1-R5 windows). The first time the local door wire, on
# either name, has had an oracle.
#
# This is the first stage to run an *authenticated* edge. The devices stage runs
# an Unauthenticated one on purpose, which starts a web server and nothing else.
# ── bridge: the IoT bridge against a real edge ───────────────────────────────
#
# Cambridge-Hackspace/spaces-iot-bridge makes a Zigbee plug appear to this edge
# as a `power` module by speaking the resource/* wire on its behalf. Everything
# in its own repository is tested against a fake broker; this is the only place
# it meets a real edge, a real registration and a real lease -- and it is the
# first thing on that wire that is deliberately several devices at once and is
# not firmware. Zigbee2MQTT is faked with mqtt_pub on the same broker: the plug
# is `zigbee2mqtt/<friendly>` and its commands arrive on `/set`.
#
# What this proves, in windows:
#   A. plug silent -> the bridge's power reports OMIT relay_on. "Cannot report"
#      is not "off", and the laser's stage-0 confirmation turns on that field.
#   B. member tool-on -> the edge grants -> the bridge commands the plug ON with
#      on_time -> the fake plug answers ON -> relay_on: true appears.
#   C. the signature: a RETAINED replay on reconnect is not believed. The bridge
#      is restarted under a retained {"state":"ON"}; it must ask /get and omit
#      relay_on until a live report answers.
#   D. the plug drops off the mesh -> stop-on-loss publishes resource/request/stop
#      within its debounce -> the edge refuses -> the bridge commands OFF.
#
# What it does NOT prove: anything about a real plug or Zigbee timing (#9 over
# there), and the edge acting on the stop beyond refusing the lease.
stage_bridge() {
  cases_begin bridge
  stack_paths

  if ! server_ready; then
    record_case "bridge/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit bridge
    return 1
  fi
  record_case "bridge/stack-is-up" ok
  if [[ ! -x "${ROOT}/e2e/artifacts/spaces-iot-bridge" ]]; then
    record_case "bridge/binary-built" fail "e2e/artifacts/spaces-iot-bridge is missing; build.sh clones and builds it at a tag"
    emit_junit bridge
    return 1
  fi
  record_case "bridge/binary-built" ok

  # Setup: admin, tool, member+card, the EDGE registered and bound, both configs,
  # the broker logins, and an invite for the bridge to claim itself.
  run_node bridge.mjs setup "${MQTT_PORT}" "${CARDS_DEVICE_PEPPER}" >"${OUT}/logs/bridge-setup.log" 2>&1 || true
  absorb_driver_cases || true
  if [[ ! -f "${STACK_DIR}/bridge-invite" ]]; then
    record_case "bridge/setup" fail "setup wrote no invite; see logs/bridge-setup.log"
    emit_junit bridge
    return 1
  fi
  record_case "bridge/setup" ok

  # The bridge registers ITSELF with its own subcommand. That is the real path:
  # host MAC, platform linux, the capabilities shape the firmware crate cannot
  # express, and an identity file it refuses to overwrite.
  #
  # Start from none. Identities left by an earlier run on the same session
  # name devices that run's database had, not this one's, and the bridge
  # rightly refuses to overwrite them: kept, they fail registers-itself on
  # every run after the first. The refusal is still asserted below, against
  # the identity this run writes.
  rm -rf "${STACK_DIR}/bridge-identities"
  mkdir -p "${STACK_DIR}/bridge-identities"
  if register_bridge extractor "$(cat "${STACK_DIR}/bridge-invite")" \
    && [[ -s "${STACK_DIR}/bridge-identities/extractor.toml" ]]; then
    record_case "bridge/registers-itself" ok
  else
    record_case "bridge/registers-itself" fail "register did not write the identity; see logs/spaces-iot-bridge-register.log"
    emit_junit bridge
    return 1
  fi
  if register_bridge extractor "$(cat "${STACK_DIR}/bridge-invite")" 2>/dev/null; then
    record_case "bridge/never-re-registers" fail "a second register succeeded; a live identity was overwritten"
  else
    record_case "bridge/never-re-registers" ok
  fi
  # The two Home Assistant locks (#20) and door A's contact (#25) are
  # identities of their own: the same register subcommand, which declares
  # the locks power AND strike, and the contact a sensor.
  local lock
  for lock in door-a door-b door-a-contact; do
    if register_bridge "${lock}" "$(cat "${STACK_DIR}/bridge-invite-${lock}")" \
      && [[ -s "${STACK_DIR}/bridge-identities/${lock}.toml" ]]; then
      record_case "bridge/${lock}-registers" ok
    else
      record_case "bridge/${lock}-registers" fail "register did not write ${lock}'s identity; see logs/spaces-iot-bridge-register.log"
      emit_junit bridge
      return 1
    fi
  done
  run_node bridge.mjs bind >"${OUT}/logs/bridge-bind.log" 2>&1 || true
  absorb_driver_cases || true

  local edge_port=8080
  if tcp_open "${edge_port}"; then
    record_case "bridge/port-is-free" fail "something is already listening on ${edge_port}"
    emit_junit bridge
    return 1
  fi
  local fixture="${STACK_DIR}/bridge-edge-frontend"
  mkdir -p "${fixture}"
  printf '<!doctype html><title>bridge</title>\n' >"${fixture}/index.html"
  if ! start_edge css-edge "${fixture}" edge-bridge.config.toml; then
    record_case "bridge/edge-starts" fail "could not start css-edge"
    emit_junit bridge
    return 1
  fi
  if wait_for "css-edge to sync its wiring" 60 edge_logged "Module state synced from remote"; then
    record_case "bridge/edge-fetched-its-wiring" ok
  else
    record_case "bridge/edge-fetched-its-wiring" fail "css-edge never logged a module-state sync"
    stop_edge
    emit_junit bridge
    return 1
  fi
  # The syncs are logged before the edge subscribes (see edge_listening); the
  # bridge's relays and the badge below are only heard after it does.
  if wait_for "css-edge to subscribe to the request topics" 30 edge_listening; then
    record_case "bridge/edge-is-listening" ok
  else
    record_case "bridge/edge-is-listening" fail \
      "css-edge never logged its local subscription; nothing published below would reach it"
  fi
  # The doors are decided from the compiled door snapshot, which the edge must
  # have received before a badge at one means anything (as the lease stage).
  run_node bridge.mjs republish >"${OUT}/logs/bridge-republish.log" 2>&1 || true
  absorb_driver_cases || true
  if wait_for "css-edge to receive the door snapshot" 30 edge_logged "Doors state updated"; then
    record_case "bridge/edge-received-the-door-snapshot" ok
  else
    record_case "bridge/edge-received-the-door-snapshot" fail "css-edge never logged a doors/state snapshot; windows E and F cannot be about the decision"
  fi

  local friendly="e2e/plug/extractor" tool card door_a door_b
  tool="$(cat "${STACK_DIR}/bridge-tool-id")"
  card="$(cat "${STACK_DIR}/bridge-card")"
  door_a="$(cat "${STACK_DIR}/bridge-door-a-id")"
  door_b="$(cat "${STACK_DIR}/bridge-door-b-id")"

  # The fake Home Assistant, before the bridge, so the bridge's first connect
  # succeeds rather than backs off. Both locks start locked.
  start_fake_ha lock.door_a=locked lock.door_b=locked binary_sensor.door_a_contact=off
  if wait_for "the fake Home Assistant to listen" 20 fake_ha_logged "listening on"; then
    record_case "bridge/fake-ha-starts" ok
  else
    record_case "bridge/fake-ha-starts" fail "fake-ha.mjs never logged listening; see logs/fake-ha.log"
    stop_fake_ha
    stop_edge
    emit_junit bridge
    return 1
  fi

  start_bridge
  if wait_for "the bridge to connect to both brokers" 30 bridge_logged "edge: connected"; then
    record_case "bridge/bridge-starts" ok
  else
    record_case "bridge/bridge-starts" fail "the bridge never logged edge: connected; see logs/spaces-iot-bridge-live.log"
    stop_bridge
    stop_fake_ha
    stop_edge
    emit_junit bridge
    return 1
  fi
  if wait_for "the bridge to authenticate with Home Assistant" 20 bridge_logged "ha: connected and authenticated"; then
    record_case "bridge/bridge-reaches-home-assistant" ok
  else
    record_case "bridge/bridge-reaches-home-assistant" fail "the bridge never logged ha: connected and authenticated; windows E and F cannot pass"
  fi

  # Every window below is judged from one recording of the whole stage
  # (journeys/bridge-timeline.mjs), and every step waits for the event that
  # should follow the one before rather than sleeping a guess (#234). Two
  # timers run underneath: the bridge's 10 s stop-on-loss, which an
  # unanswered ON trips, and the doors' 3 s strike pulse. A step that sleeps
  # races them, and on a loaded guest it loses -- window C's live ON came
  # after the debounce and window D found its session already stopped;
  # window G's enclosure opened 3.7 s after its capture had closed. Waiting
  # on the event keeps each action a report interval behind its cause.
  #
  # The waits only pace. When one times out the stage carries on, and the
  # driver's verdict names what the recording is missing.
  local timeline="${STACK_DIR}/bridge-timeline.txt"
  local at
  rm -f "${timeline}.marks"
  if timeline_start "${timeline}"; then
    record_case "bridge/the-timeline-is-recording" ok
  else
    record_case "bridge/the-timeline-is-recording" fail \
      "the recorder wrote nothing in 20 s; every window will report its anchors missing"
  fi
  local dev_id contact_id lock_a lock_b
  dev_id="$(cat "${STACK_DIR}/bridge-device-id")"
  contact_id="$(cat "${STACK_DIR}/bridge-door-a-contact-device-id")"
  lock_a="$(cat "${STACK_DIR}/bridge-door-a-device-id")"
  lock_b="$(cat "${STACK_DIR}/bridge-door-b-device-id")"

  # Window A: the plug has said nothing. Every power report must omit
  # relay_on -- judged from the start of the recording to the badge, once
  # there is a report to judge.
  timeline_wait "a power report from the silent plug" 20 "${timeline}" 0 \
    resource/request/power "\"device_id\":\"${dev_id}\"" >/dev/null || true

  # Window B: member tool-on -> grant -> the bridge commands the plug ON, and
  # the plug answers at once: an ON unanswered for 10 s is a loss.
  timeline_mark "${timeline}" scanB
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/scan" "{\"card\":\"${card}\",\"resource\":\"${tool}\"}" || true
  timeline_wait "the bridge's ON for the plug" 20 "${timeline}" "${at}" \
    "zigbee2mqtt/${friendly}/set" '"state":"ON"' >/dev/null || true
  timeline_mark "${timeline}" liveB
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "zigbee2mqtt/${friendly}" '{"state":"ON"}' || true
  timeline_wait "relay_on: true after the plug's ON" 20 "${timeline}" "${at}" \
    resource/request/power "\"device_id\":\"${dev_id}\"" '"relay_on":true' >/dev/null || true

  # Window C: a retained replay must not be believed. Stop the bridge, leave a
  # retained ON on the state topic, start it again: it must /get, and omit
  # relay_on until a LIVE report answers. The bridge is leased throughout (the
  # member is still on), so from its start the 10 s debounce is running: the
  # live ON goes the moment the /get and one report have been seen.
  stop_bridge
  timeline_mark "${timeline}" restart
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "zigbee2mqtt/${friendly}" '{"state":"ON"}' retain || true
  start_bridge
  if at="$(timeline_wait "the restarted bridge's /get" 30 "${timeline}" "${at}" "zigbee2mqtt/${friendly}/get")"; then
    timeline_wait "a report from the restarted bridge" 10 "${timeline}" "${at}" \
      resource/request/power "\"device_id\":\"${dev_id}\"" >/dev/null || true
  fi
  timeline_mark "${timeline}" liveC
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "zigbee2mqtt/${friendly}" '{"state":"ON"}' || true
  timeline_wait "relay_on: true after the live ON" 20 "${timeline}" "${at}" \
    resource/request/power "\"device_id\":\"${dev_id}\"" '"relay_on":true' >/dev/null || true
  # Clear the retained message so the next run starts clean.
  mqtt_pub "zigbee2mqtt/${friendly}" "" retain || true

  # Window D: the plug leaves the mesh -> stop-on-loss (10 s) -> refusal -> OFF.
  timeline_mark "${timeline}" offline
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "zigbee2mqtt/${friendly}/availability" "offline" || true
  if at="$(timeline_wait "the stop on the plug's loss" 40 "${timeline}" "${at}" \
    resource/request/stop "\"resource\":\"${tool}\"")"; then
    timeline_wait "the bridge's OFF on the refusal" 15 "${timeline}" "${at}" \
      "zigbee2mqtt/${friendly}/set" '"state":"OFF"' >/dev/null || true
  fi

  # Window E (#20): a badge at door A, which is momentary with a 3000 ms
  # strike pulse on the LOCK's own strike binding. The edge leases the lock
  # for exactly the pulse: the bridge unlocks on the grant, reports unlocked
  # as on, and relocks on the withdrawal.
  timeline_mark "${timeline}" scanE
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/scan" "{\"card\":\"${card}\",\"resource\":\"${door_a}\"}" || true
  if at="$(timeline_wait "door A's lock granted" 20 "${timeline}" "${at}" \
    resource/lease "\"device_id\":\"${lock_a}\"" '"grant":true')"; then
    timeline_wait "door A's lock withdrawn after its pulse" 20 "${timeline}" "${at}" \
      resource/lease "\"device_id\":\"${lock_a}\"" '"grant":false' >/dev/null || true
  fi
  wait_for "door A to be relocked" 15 ha_called lock.door_a lock 1 || true

  # Window F (#20): door B is until_stopped, so its lease outlives the pulse.
  # Then Home Assistant loses the lock -- the fixture reports it unavailable --
  # and stop-on-loss must end the session within its 10 s debounce; the
  # withdrawal that follows relocks it. The lease is left three seconds past
  # the pulse before the loss, so "outlives" has ticks to judge.
  timeline_mark "${timeline}" scanF
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/scan" "{\"card\":\"${card}\",\"resource\":\"${door_b}\"}" || true
  timeline_wait "door B's lock granted" 20 "${timeline}" "${at}" \
    resource/lease "\"device_id\":\"${lock_b}\"" '"grant":true' >/dev/null || true
  sleep 6
  timeline_mark "${timeline}" injectF
  at="$(timeline_lines "${timeline}")"
  printf '{"entity_id":"lock.door_b","state":"unavailable"}\n' >"${STACK_DIR}/fake-ha-inject.json"
  timeline_wait "the stop on door B's loss" 40 "${timeline}" "${at}" \
    resource/request/stop "\"resource\":\"${door_b}\"" >/dev/null || true
  wait_for "door B to be relocked" 15 ha_called lock.door_b lock 1 || true

  # Window G (#25): the tool's enclosure contact, a sensor module. The bridge
  # has reported it as door_open: false since it connected. A badge at the
  # TOOL (its session was stopped in window D) grants the plug again -- the
  # trip is satisfied by the reading -- and the enclosure opens at once, well
  # inside the 10 s an unanswered ON would take to stop it: the fixture flips
  # the contact on, the edge trips the tool (Tripped("door_open")), and the
  # bridge switches the plug OFF on the refusal.
  timeline_mark "${timeline}" scanG
  at="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/scan" "{\"card\":\"${card}\",\"resource\":\"${tool}\"}" || true
  timeline_wait "the plug granted with the enclosure shut" 20 "${timeline}" "${at}" \
    resource/lease "\"device_id\":\"${dev_id}\"" '"grant":true' >/dev/null || true
  timeline_mark "${timeline}" injectG
  at="$(timeline_lines "${timeline}")"
  printf '{"entity_id":"binary_sensor.door_a_contact","state":"on"}\n' >"${STACK_DIR}/fake-ha-inject.json"
  if at="$(timeline_wait "the contact's door_open reading" 15 "${timeline}" "${at}" \
    resource/request/condition "\"device_id\":\"${contact_id}\"" '"asserted":true')"; then
    timeline_wait "the bridge's OFF on the trip" 15 "${timeline}" "${at}" \
      "zigbee2mqtt/${friendly}/set" '"state":"OFF"' >/dev/null || true
  fi
  # A tick more, so the trip's refusal and the OFF are both recorded.
  sleep 1
  timeline_mark "${timeline}" end
  timeline_stop

  # The driver's verdicts are the stage's verdicts. Without this line the
  # first run of this stage reported "7 case(s), 0 failure(s)" while the
  # driver had written four FAILs to bridge.log that nothing read.
  run_node bridge.mjs assert >"${OUT}/logs/bridge.log" 2>&1 || true
  absorb_driver_cases || true
  stop_bridge
  stop_fake_ha
  stop_edge
  emit_junit bridge
}

# A sensor's reading over the wire (#213). Until #213 the coordinator could
# debounce, gate and trip on a condition but nothing could deliver one:
# `ModuleState::observe` was reached only from tests. This stage is the proof
# that a reading published on resource/request/condition by a bound sensor
# reaches the same evaluate() -- and that one from a stranger does not.
stage_conditions() {
  cases_begin conditions
  stack_paths

  if ! server_ready; then
    record_case "conditions/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit conditions
    return 1
  fi
  record_case "conditions/stack-is-up" ok

  run_node conditions.mjs setup "${MQTT_PORT}" "${CARDS_DEVICE_PEPPER}" >"${OUT}/logs/conditions-setup.log" 2>&1 || true
  absorb_driver_cases || true
  if [[ ! -f "${STACK_DIR}/cond-plug-id" ]]; then
    record_case "conditions/setup" fail "setup wrote no fixture; see logs/conditions-setup.log"
    emit_junit conditions
    return 1
  fi
  record_case "conditions/setup" ok

  local edge_port=8080
  if tcp_open "${edge_port}"; then
    record_case "conditions/port-is-free" fail "something is already listening on ${edge_port}"
    emit_junit conditions
    return 1
  fi
  local fixture="${STACK_DIR}/cond-edge-frontend"
  mkdir -p "${fixture}"
  printf '<!doctype html><title>conditions</title>\n' >"${fixture}/index.html"
  if ! start_edge css-edge "${fixture}" edge-cond.config.toml; then
    record_case "conditions/edge-starts" fail "could not start css-edge"
    emit_junit conditions
    return 1
  fi
  if wait_for "css-edge to sync its wiring" 60 edge_logged "Module state synced from remote"; then
    record_case "conditions/edge-fetched-its-wiring" ok
  else
    record_case "conditions/edge-fetched-its-wiring" fail "css-edge never logged a module-state sync"
    stop_edge
    emit_junit conditions
    return 1
  fi
  # The wiring says what is bound; the resource policy says who may use it.
  # They are separate fetches, and on a loaded guest the policy has landed
  # seconds after the wiring: a badge before it is refused by the edge for
  # want of a card list, the tool is never in use, and step 3 fails as
  # NotInUse ten steps from its cause. Wait for both, as the lease stage does.
  if wait_for "css-edge to sync the resource policy" 60 edge_logged "Resource policy synced from remote"; then
    record_case "conditions/edge-synced-the-resource-policy" ok
  else
    record_case "conditions/edge-synced-the-resource-policy" fail \
      "css-edge never logged a resource policy sync; the badge below would be refused for want of it"
    stop_edge
    emit_junit conditions
    return 1
  fi
  # The syncs are logged before the edge subscribes (see edge_listening), so
  # a pulse sent on the syncs alone can reach nobody.
  if wait_for "css-edge to subscribe to the request topics" 30 edge_listening; then
    record_case "conditions/edge-is-listening" ok
  else
    record_case "conditions/edge-is-listening" fail \
      "css-edge never logged its local subscription; nothing published below would reach it"
    stop_edge
    emit_junit conditions
    return 1
  fi

  local tool card plug sensor
  tool="$(cat "${STACK_DIR}/cond-tool")"
  card="$(cat "${STACK_DIR}/cond-card")"
  plug="$(cat "${STACK_DIR}/cond-plug-id")"
  sensor="$(cat "${STACK_DIR}/cond-sensor-id")"

  # Both devices alive once; the edge's offline window is two minutes, so
  # liveness is not the reason for any refusal below.
  mqtt_pub "resource/request/alive" "{\"device_id\":\"${plug}\"}" || true
  mqtt_pub "resource/request/alive" "{\"device_id\":\"${sensor}\"}" || true
  # And heard, not merely sent: the precondition for every window below,
  # asserted as itself so a lost pulse fails here and not as five reasons that
  # say ModuleOffline. Unobserved is the first refusal past the liveness
  # check, so a lease saying it means both pulses were credited.
  if wait_for "the edge to credit both pulses" 15 lease_seen "\"device_id\":\"${plug}\"" Unobserved; then
    record_case "conditions/both-devices-are-heard-from" ok
  else
    record_case "conditions/both-devices-are-heard-from" fail \
      "no lease to the plug got past the liveness check after both alive pulses"
  fi

  # 1. A badge: the session opens, and the plug is refused because door_open
  #    has never been observed. Not offline, not not-in-use: unobserved.
  #
  #    The edge checks conditions before whether the tool is in use, so an
  #    Unobserved refusal says nothing about the session. The badge's own
  #    reply is what shows it opened; it is captured from before the badge,
  #    and asserted first, so a refused badge fails here rather than as a
  #    mystery in step 3.
  mqtt_sub "resource/response/scan" 3 "${STACK_DIR}/cond-scan-1.txt" &
  local scan_1=$!
  sleep 1
  mqtt_pub "resource/request/scan" "{\"card\":\"${card}\",\"resource\":\"${tool}\"}" || true
  wait "${scan_1}" || true
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/cond-lease-1.txt"

  # 2. A stranger says the door is shut. The edge must drop it, by name.
  mqtt_pub "resource/request/condition" \
    "{\"device_id\":\"not-a-device\",\"resource\":\"${tool}\",\"condition\":\"door_open\",\"asserted\":false}" || true
  sleep 1
  mqtt_sub "resource/lease" 3 "${STACK_DIR}/cond-lease-2.txt"
  if edge_logged "holds no binding on it; dropped"; then
    record_case "conditions/2-the-edge-names-why-it-dropped-the-stranger" ok
  else
    record_case "conditions/2-the-edge-names-why-it-dropped-the-stranger" fail "no 'holds no binding' warning in the edge log"
  fi

  # 3. The bound sensor says the door is shut: observed, and granted.
  mqtt_pub "resource/request/condition" \
    "{\"device_id\":\"${sensor}\",\"resource\":\"${tool}\",\"condition\":\"door_open\",\"asserted\":false}" || true
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/cond-lease-3.txt"

  # 4. The door opens mid-session: tripped.
  #
  # Listen first. The edge names the trip once, on its first decision after
  # the door opens, and that decision latches it: every decision after says
  # Latched instead. A capture started after the publish misses that one
  # message whenever the edge decides before the subscriber attaches, and
  # the window then holds only Latched.
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/cond-lease-4.txt" &
  local lease_4=$!
  sleep 1
  mqtt_pub "resource/request/condition" \
    "{\"device_id\":\"${sensor}\",\"resource\":\"${tool}\",\"condition\":\"door_open\",\"asserted\":true}" || true
  wait "${lease_4}" || true

  # 5. The door shuts again. A trip latches: still refused until re-auth.
  mqtt_pub "resource/request/condition" \
    "{\"device_id\":\"${sensor}\",\"resource\":\"${tool}\",\"condition\":\"door_open\",\"asserted\":false}" || true
  sleep 1
  mqtt_sub "resource/lease" 3 "${STACK_DIR}/cond-lease-5.txt"

  run_node conditions.mjs assert >"${OUT}/logs/conditions.log" 2>&1 || true
  absorb_driver_cases || true
  stop_edge
  emit_junit conditions
}

stage_lease() {
  cases_begin lease
  stack_paths

  if ! server_ready; then
    record_case "lease/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit lease
    return 1
  fi
  record_case "lease/stack-is-up" ok

  if tcp_open "${MQTT_PORT}"; then
    record_case "lease/broker-is-up" ok
  else
    record_case "lease/broker-is-up" fail "nothing is listening on ${MQTT_PORT}"
    emit_junit lease
    return 1
  fi

  run_node lease.mjs setup "${MQTT_PORT}" "${CARDS_DEVICE_PEPPER}" >"${OUT}/logs/lease-setup.log" 2>&1 || true
  absorb_driver_cases || true
  # #241 stage 2: a tool bound to this edge, set to sign in, so the edge's first
  # policy sync carries it. Asserted by edgesignin.mjs after the scan below.
  run_node edgesignin.mjs setup >"${OUT}/logs/edgesignin-setup.log" 2>&1 || true
  absorb_driver_cases || true
  # #249: a tool bound to this edge that requires signed messages, with a
  # reader and a plug whose keys the driver keeps. Before the edge starts, so
  # its first module-state and module-keys polls carry them.
  run_node signedwire.mjs setup >"${OUT}/logs/signedwire-setup.log" 2>&1 || true
  absorb_driver_cases || true

  # A cluster that cannot store an emoji invite code cannot register a device,
  # so there is nothing to bind and nothing to coordinate. The driver records
  # the skip; the rest of the stage has no subject.
  if [[ -f "${STACK_DIR}/lease-skipped" ]]; then
    collect_server_log
    emit_junit lease "skipped=encoding"
    return 0
  fi

  local edge_port=8080
  if tcp_open "${edge_port}"; then
    record_case "lease/port-is-free" fail \
      "something is already listening on ${edge_port}; css-edge hardcodes it"
    emit_junit lease
    return 1
  fi
  record_case "lease/port-is-free" ok

  local fixture="${STACK_DIR}/lease-edge-frontend"
  mkdir -p "${fixture}"
  printf '<!doctype html><title>lease</title>\n' >"${fixture}/index.html"

  if ! start_edge css-edge "${fixture}" edge-lease.config.toml; then
    record_case "lease/edge-starts" fail "could not start css-edge"
    emit_junit lease
    return 1
  fi

  local wiring_asked wiring_took
  wiring_asked=$(date +%s)
  if wait_for "css-edge to sync its wiring" 60 edge_logged "Module state synced from remote"; then
    record_case "lease/edge-fetched-its-wiring" ok
    # #180: the edge's first call at boot used to wait on the whole site's
    # allow-list fan-out, and this crept from 33 s to past the 60 s wait as
    # the battery accumulated devices. A number, so a regression is a number.
    wiring_took=$(($(date +%s) - wiring_asked))
    if ((wiring_took <= 10)); then
      record_case "lease/edge-wiring-sync-is-prompt" ok "${wiring_took}s"
    else
      record_case "lease/edge-wiring-sync-is-prompt" fail \
        "css-edge took ${wiring_took}s to sync its wiring; the fan-out is back in the edge's boot path (#180)"
    fi
  else
    # Worth its own case rather than letting the windows fail obscurely: with no
    # wiring the coordinator has nothing to evaluate, so every window would be
    # empty and read as "the watchdog is broken".
    record_case "lease/edge-fetched-its-wiring" fail \
      "css-edge never logged a module-state sync; it has no wiring, so there is nothing to coordinate"
    stop_edge
    collect_server_log
    emit_junit lease
    return 1
  fi
  # #191: the policy is the one shape; the edge polls it where it polled the
  # allow-list. A line here means the server built it and the edge parsed it.
  if wait_for "css-edge to sync the resource policy" 60 edge_logged "Resource policy synced from remote"; then
    record_case "lease/edge-synced-the-resource-policy" ok
  else
    record_case "lease/edge-synced-the-resource-policy" fail \
      "css-edge never logged a resource policy sync; every local decision below is from the aliases or nothing"
  fi
  # The syncs are logged before the edge subscribes (see edge_listening).
  if wait_for "css-edge to subscribe to the request topics" 30 edge_listening; then
    record_case "lease/edge-is-listening" ok
  else
    record_case "lease/edge-is-listening" fail \
      "css-edge never logged its local subscription; nothing published below would reach it"
  fi

  # Written as plain files by the setup driver rather than parsed out of its
  # JSON here: a shell JSON reader is a dependency and a bug surface, and these
  # are two opaque strings.
  local dev tool sensor plug2 card
  dev="$(cat "${STACK_DIR}/lease-device-id")"
  tool="$(cat "${STACK_DIR}/lease-tool-id")"
  sensor="$(cat "${STACK_DIR}/lease-sensor-id")"
  plug2="$(cat "${STACK_DIR}/lease-plug2-id")"
  card="$(cat "${STACK_DIR}/lease-card")"

  # The recording that windows 2a-2d are judged from (stack.sh timeline_start
  # says why they cannot be windows of their own). Started before window 1 so
  # #192's alias check covers the whole session, not four seconds of it.
  local timeline="${STACK_DIR}/lease-timeline.txt"
  rm -f "${timeline}.marks"
  if timeline_start "${timeline}"; then
    record_case "lease/the-timeline-is-recording" ok
  else
    record_case "lease/the-timeline-is-recording" fail \
      "the recorder wrote nothing in 20 s; every timed claim below will report its anchor missing"
  fi

  # Window 1: the module has reported nothing, so the lease must be refused.
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/lease-window-1.txt"

  # One power report, naming the device. This is the liveness ingest: without
  # it a fail_off binding looks permanently silent and is refused forever.
  local reported
  reported="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/power" \
    "{\"resource\":\"${tool}\",\"device_id\":\"${dev}\",\"draw_now\":0.0}" || true

  # The second plug (#179) pulses now, before window 1b, so that the sensor is
  # the ONLY silent fail_off binding in that window and its refusal can name
  # it. The second plug's own liveness is not what 1b is about.
  mqtt_pub "resource/request/alive" "{\"device_id\":\"${plug2}\"}" || true

  # Both credited before 1b opens. Sent is not heard: a lease 40 ms after the
  # pulse once still called plug2 offline (stack.sh lease_seen). The modules
  # are checked plug, plug2, sensor, so the first lease naming the sensor
  # means the two before it were credited.
  if timeline_wait "the plugs to be credited" 15 "${timeline}" "${reported}" resource/lease \
    "\"device_id\":\"${dev}\"" 'lease sensor' >/dev/null; then
    record_case "lease/both-plugs-are-heard-from-before-1b" ok
  else
    record_case "lease/both-plugs-are-heard-from-before-1b" fail \
      "no lease after the power report and plug2's pulse named the sensor as the silent module"
  fi

  # Window 1b (#170): the plug has reported, and the answer must STILL be no,
  # because the fail_off SENSOR on the same tool has not. This is the
  # discriminating step: it shows the sensor's silence is what denies, rather
  # than the plug's. (The READER on the tool never reports at all, and its
  # default no longer withholds the lease -- window 2 is the proof of that.)
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/lease-window-1b.txt"

  # The pulse. A sensor cannot send a power report -- it has no power -- so this
  # is the only way it can be heard from, and the only way a fail_off binding on
  # a non-power device can ever be satisfied.
  local pulsed
  pulsed="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/alive" "{\"device_id\":\"${sensor}\"}" || true

  # Credited before 1c opens, for the same reason. NotInUse is the first
  # refusal past liveness and the interlocks, so it says the sensor was heard.
  if timeline_wait "the sensor to be credited" 15 "${timeline}" "${pulsed}" resource/lease \
    "\"device_id\":\"${dev}\"" NotInUse >/dev/null; then
    record_case "lease/the-sensor-is-heard-from-before-1c" ok
  else
    record_case "lease/the-sensor-is-heard-from-before-1c" fail \
      "no lease after the sensor's pulse got past the liveness check"
  fi

  # Window 1c (#179): every module alive, every interlock satisfied, and NOBODY
  # signed on. The answer must still be no, with NotInUse.
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/lease-window-1c.txt"

  # The member signs on at the edge. The reply is captured so a session that
  # never opened is reported as that, not as a sequencing failure later.
  # A scan on the resource-shaped wire (#182), answered on the resource-shaped
  # reply topic. The #166 section below proves the reply's envelope, and that
  # the alias pair is gone (#192).
  mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/lease-toolon-reply.txt" &
  local lease_toolon_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"${card}\",\"resource\":\"${tool}\"}" || true
  wait "${lease_toolon_sub}" || true

  # Window 2: same coordinator, same rules, and the answer has to change -- for
  # the FIRST stage. The second (#179) must get nothing: it waits for the first
  # to confirm it energized.
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/lease-window-2.txt"

  # The first plug confirms: relay_on true. This, not the lease having been
  # sent, is what the second stage waits for -- for 3 s, and the stage waits
  # with it, on the event and not the clock: until the second plug's first
  # grant is in the timeline. The driver judges 2a (silent inside the delay)
  # and 2b (granted after it) from the confirm's own timestamp.
  timeline_mark "${timeline}" confirm
  local confirmed
  confirmed="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/power" \
    "{\"resource\":\"${tool}\",\"device_id\":\"${dev}\",\"draw_now\":0.3,\"relay_on\":true}" || true
  timeline_wait "the second stage's grant" 20 "${timeline}" "${confirmed}" resource/lease \
    "\"device_id\":\"${plug2}\"" '"grant":true' >/dev/null || true
  # Three more ticks before the stop, so 2b holds grants plainly before it.
  # Without them, on CI's host broker the stop went out within milliseconds
  # of the first grant and 2b -- which ends a tick before the stop -- had
  # nothing to judge. The self-test models this hold (HOLD_MS); change both.
  sleep 1.5

  # The member signs off, on the resource-shaped stop (#182). First stage
  # refused at once; second runs on 3 s. Again the stage waits for the event
  # -- the second plug's first refusal, the run-on's end -- and then two more
  # seconds of ticks, so 2d has refusals to judge past the run-on's last tick.
  # Never less than 6 s after the stop, so an edge that refuses AT ONCE (no
  # run-on) still leaves 2d something to judge rather than an empty slice.
  timeline_mark "${timeline}" stop
  local stopped since_stop=${SECONDS}
  stopped="$(timeline_lines "${timeline}")"
  mqtt_pub "resource/request/stop" \
    "{\"card\":\"${card}\",\"resource\":\"${tool}\"}" || true
  timeline_wait "the end of the second stage's run-on" 20 "${timeline}" "${stopped}" resource/lease \
    "\"device_id\":\"${plug2}\"" '"grant":false' >/dev/null || true
  sleep 2
  while ((SECONDS - since_stop < 6)); do sleep 0.5; done
  timeline_mark "${timeline}" end
  timeline_stop

  # ---- the room (#182): a door, a tool and a room through the same topics --
  #
  # The same edge, the same broker, the same scan topic. The room is a DOOR
  # with a coordinator, a latch box bound as reader and strike, a power binding
  # of its own and an until_stopped session profile; the front door is a plain
  # momentary one. Both are decided by css-edge from the compiled door snapshot,
  # which the stage republishes now that the edge is connected to receive it.
  local room front
  room="$(cat "${STACK_DIR}/lease-room-id")"
  front="$(cat "${STACK_DIR}/lease-front-id")"
  run_node lease.mjs republish >"${OUT}/logs/lease-republish.log" 2>&1 || true
  absorb_driver_cases || true
  if wait_for "css-edge to receive the door snapshot" 30 edge_logged "Doors state updated"; then
    record_case "lease/edge-received-the-door-snapshot" ok
  else
    record_case "lease/edge-received-the-door-snapshot" fail \
      "css-edge never logged a doors/state snapshot; the room windows below cannot be about the decision"
  fi

  # R1: a badge at the room. Captured on the resource reply topic, and in
  # parallel on the old door alias (#192), which must stay empty: the grant on
  # the resource topic is the control that makes the empty alias window a
  # proof rather than silence.
  mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/lease-room-scan.txt" &
  local room_scan_sub=$!
  mqtt_sub "door/response/unlock" 4 "${STACK_DIR}/lease-room-unlock.txt" &
  local room_unlock_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"${card}\",\"resource\":\"${room}\"}" || true
  wait "${room_scan_sub}" || true
  wait "${room_unlock_sub}" || true

  # R2: the pulse is over inside this window; the room's power is not.
  mqtt_sub "resource/lease" 4 "${STACK_DIR}/lease-room-leased.txt"
  # #190: and the PLATFORM knows the room is in use, and by whom.
  run_node lease.mjs room-open >"${OUT}/logs/lease-room-open.log" 2>&1 || true
  absorb_driver_cases || true

  # R3: the latch box's stop button -- a stop with no card, naming the room.
  mqtt_pub "resource/request/stop" "{\"resource\":\"${room}\"}" || true
  mqtt_sub "resource/lease" 3 "${STACK_DIR}/lease-room-stopped.txt"
  # #190: and the platform's record is closed by the same stop.
  run_node lease.mjs room-closed >"${OUT}/logs/lease-room-closed.log" 2>&1 || true
  absorb_driver_cases || true

  # R4: the plain door: a pulse, and nothing leased.
  mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/lease-front-scan.txt" &
  local front_scan_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"${card}\",\"resource\":\"${front}\"}" || true
  wait "${front_scan_sub}" || true
  mqtt_sub "resource/lease" 3 "${STACK_DIR}/lease-front-leases.txt"

  # R5: a card nobody holds, at the room.
  mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/lease-room-denied.txt" &
  local room_denied_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"E2E-NOSUCHCARD-182\",\"resource\":\"${room}\"}" || true
  wait "${room_denied_sub}" || true

  # ---- the tool-on reply must name the tool it answers (#166) --------------
  #
  # Borrowing this stage's fixture rather than standing up a second one: it
  # already has a registered device, a bound tool and a synced authenticated
  # edge, which is everything the exchange needs. It runs here, before the edge
  # is stopped, and touches none of the lease windows.
  #
  # The card is deliberately one that resolves to nobody. A DENIAL exercises the
  # same publish site as a grant and needs no card fixture, so the assertion is
  # about the envelope rather than about authorization -- and a reply that
  # refuses must still say what it refused.
  #
  # SUBSCRIBE BEFORE PUBLISH, which mqtt_sub cannot express on its own: it
  # blocks for its whole window. So it is backgrounded and given a second to
  # attach. That second is a race in principle; the window is 6s against a
  # reply the edge emits immediately, and a missed attach presents as the
  # driver's "the edge answers at all" case failing loudly rather than as a
  # wrong answer.
  local other_tool="e2e-no-such-tool-166"
  printf '%s' "${other_tool}" >"${STACK_DIR}/toolon-other-id"

  mqtt_sub "resource/response/scan" 6 "${STACK_DIR}/toolon-reply-own.txt" &
  local toolon_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"E2E-NOSUCHCARD-166\",\"resource\":\"${tool}\"}" || true
  wait "${toolon_sub}" || true

  # The second request names a tool that exists nowhere. Its own id coming back
  # is what distinguishes an echo from a constant; one request cannot.
  mqtt_sub "resource/response/scan" 6 "${STACK_DIR}/toolon-reply-other.txt" &
  toolon_sub=$!
  sleep 1
  mqtt_pub "resource/request/scan" \
    "{\"card\":\"E2E-NOSUCHCARD-166\",\"resource\":\"${other_tool}\"}" || true
  wait "${toolon_sub}" || true

  # ---- the aliases are gone (#192) -----------------------------------------
  #
  # The same request on the old tool-on name, with BOTH reply names watched:
  # nothing may answer on either, within a window longer than the edge takes
  # to answer the request above. The capture just before this is the control:
  # the edge was up and answering a scan a second ago, so an empty window is
  # the alias being gone, not the edge being dead. Asserted by toolonreply.mjs.
  mqtt_sub "toolguard/response/tool-on" 6 "${STACK_DIR}/toolon-alias-reply.txt" &
  toolon_sub=$!
  mqtt_sub "resource/response/scan" 6 "${STACK_DIR}/toolon-alias-leak.txt" &
  local toolon_leak_sub=$!
  sleep 1
  mqtt_pub "toolguard/request/tool-on" \
    "{\"card\":\"E2E-NOSUCHCARD-166\",\"tool_id\":\"${tool}\"}" || true
  wait "${toolon_sub}" || true
  wait "${toolon_leak_sub}" || true

  # ---- a sign-in decided at the edge (#241, stage 2) ------------------------
  #
  # The member's card at the tool set to sign in: the edge decides the yes from
  # its principals, then asks the server for the sign-in and puts it on this
  # reply. Subscribe before publish, as above. Asserted by edgesignin.mjs.
  if [[ -s "${STACK_DIR}/edgesignin-tool" ]]; then
    local signin_tool
    signin_tool="$(cat "${STACK_DIR}/edgesignin-tool")"
    mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/edgesignin-reply.txt" &
    local signin_sub=$!
    # The tool's plug, leased NotInUse while idle: a session opened by the tap
    # would grant it here (edgesignin.mjs).
    mqtt_sub "resource/lease" 4 "${STACK_DIR}/edgesignin-lease.txt" &
    local signin_lease_sub=$!
    sleep 1
    mqtt_pub "resource/request/scan" \
      "{\"card\":\"$(cat "${STACK_DIR}/lease-card")\",\"resource\":\"${signin_tool}\"}" || true
    wait "${signin_sub}" || true
    wait "${signin_lease_sub}" || true
  fi

  # ---- the local wire, signed (#249) -----------------------------------------
  #
  # The driver plays the tool's reader. Its first sealed message names no edge
  # nonce, so the edge answers with a hello; from that the driver writes three
  # scans with the member's card, each published in its own window, with the
  # replies and the plug's leases captured: unsigned, sealed, and the sealed one
  # again. Subscribe before publish, as above. Asserted by signedwire.mjs.
  if [[ -s "${STACK_DIR}/signedwire-tool" ]]; then
    run_node signedwire.mjs alive >"${OUT}/logs/signedwire-alive.log" 2>&1 || true
    absorb_driver_cases || true
    # Until both hellos are in, not for a fixed time (mqtt_sub's count): one
    # per reader, each from its own publish.
    mqtt_sub "resource/hello" 20 "${STACK_DIR}/signedwire-hello.txt" 2 &
    local sw_hello=$!
    sleep 1
    mqtt_pub "resource/request/alive" "$(cat "${STACK_DIR}/signedwire-alive.json")" || true
    # The open tool's reader, bound to no signed resource: said hello too.
    mqtt_pub "resource/request/alive" "$(cat "${STACK_DIR}/signedwire-alive-open.json")" || true
    wait "${sw_hello}" || true
    run_node signedwire.mjs scans >"${OUT}/logs/signedwire-scans.log" 2>&1 || true
    absorb_driver_cases || true
    local sw_kind sw_reply sw_lease
    for sw_kind in unsigned sealed; do
      mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/signedwire-${sw_kind}-reply.txt" &
      sw_reply=$!
      mqtt_sub "resource/lease" 4 "${STACK_DIR}/signedwire-${sw_kind}-leases.txt" &
      sw_lease=$!
      sleep 1
      mqtt_pub "resource/request/scan" \
        "$(cat "${STACK_DIR}/signedwire-scan-${sw_kind}.json")" || true
      wait "${sw_reply}" || true
      wait "${sw_lease}" || true
    done
    mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/signedwire-replay-reply.txt" &
    sw_reply=$!
    sleep 1
    mqtt_pub "resource/request/scan" "$(cat "${STACK_DIR}/signedwire-scan-sealed.json")" || true
    wait "${sw_reply}" || true
    # The open tool, which requires nothing: its reader's sealed scan.
    mqtt_sub "resource/response/scan" 4 "${STACK_DIR}/signedwire-open-reply.txt" &
    sw_reply=$!
    mqtt_sub "resource/lease" 4 "${STACK_DIR}/signedwire-open-leases.txt" &
    sw_lease=$!
    sleep 1
    mqtt_pub "resource/request/scan" "$(cat "${STACK_DIR}/signedwire-scan-open.json")" || true
    wait "${sw_reply}" || true
    wait "${sw_lease}" || true
  fi

  stop_edge

  # Window 3: the absence, with time allowed to pass. Opened after the edge is
  # gone and run for longer than the 3000ms TTL, so a module obeying the last
  # lease would already have cut by the time this window closes.
  mqtt_sub "resource/lease" 5 "${STACK_DIR}/lease-window-3.txt"

  run_node lease.mjs assert >"${OUT}/logs/lease.log" 2>&1 || true
  absorb_driver_cases || true

  # Reads the two captures above. Separate driver, not a mode of lease.mjs:
  # this is a claim about the tool-on envelope and not about the lease, and
  # putting it in lease.mjs would bury it under a name nobody greps for it by.
  run_node toolonreply.mjs assert >"${OUT}/logs/toolonreply.log" 2>&1 || true
  absorb_driver_cases || true

  run_node signedwire.mjs assert >"${OUT}/logs/signedwire.log" 2>&1 || true
  absorb_driver_cases || true

  run_node edgesignin.mjs assert >"${OUT}/logs/edgesignin.log" 2>&1 || true
  absorb_driver_cases || true

  collect_server_log
  emit_junit lease "driver=lease.mjs"
}

# ===========================================================================
# down -- tear the stack down

# ===========================================================================
# devices -- the one tier that can see a `cfg` branch
# ===========================================================================
# `edge/src/web_server.rs` has two `create_router` functions. The
# `#[cfg(debug_assertions)]` one serves `state.frontend_path` through a
# `ServeDir`; the `#[cfg(not(debug_assertions))]` one serves the `include_dir!`
# embedding and ignores the flag entirely.
#
# So `--frontend-path` -- the subject of fdc887c -- exists only in a debug
# build, and a release binary silently disregards it. No unit test can see that:
# `cargo test` compiles one profile, and whichever one it compiles is the only
# arm that exists as far as the test is concerned. Only running both binaries
# distinguishes them, which is why e2e/build.sh produces both.
#
# The assertion is on the *bytes served*, not on the flag being accepted. A
# binary that takes the flag and ignores it accepts it just as cheerfully.
stage_devices() {
  cases_begin devices
  stack_paths

  local fixture="${STACK_DIR}/edge-frontend"
  local marker="EDGE-FIXTURE-${RANDOM}${RANDOM}"
  mkdir -p "${fixture}"
  cat >"${fixture}/index.html" <<EOF
<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>fixture</title></head>
<body><h1>${marker}</h1></body></html>
EOF

  # An Unauthenticated edge starts the web server and nothing else -- no broker,
  # no server, no registration. That is exactly the surface being asserted here,
  # and it keeps this stage independent of the emoji device codes a non-UTF-8
  # cluster cannot store.
  cat >"${STACK_DIR}/edge.config.toml" <<'EOF'
name = "e2e-edge"
auth_status = "Unauthenticated"
remote_transport = "websocket"
toolguard_sync_interval_secs = 300
calendar_mqtt_topic = "cs/spaces/calendar/events"
calendar_sync_interval_secs = 300
EOF

  local edge_port=8080
  if tcp_open "${edge_port}"; then
    record_case "devices/port-is-free" fail \
      "something is already listening on ${edge_port}; css-edge hardcodes it"
    emit_junit devices
    return 1
  fi
  record_case "devices/port-is-free" ok

  # --- the debug build honours --frontend-path -----------------------------
  if start_edge css-edge-dbg "${fixture}"; then
    if wait_for "css-edge (debug)" 30 edge_ready "${edge_port}"; then
      record_case "devices/debug-binary-starts" ok
      local served
      served="$(http_head / "${edge_port}")"
      if [[ ${served} == *"${marker}"* ]]; then
        record_case "devices/debug-serves-the-path-it-was-given" ok
      else
        record_case "devices/debug-serves-the-path-it-was-given" fail \
          "--frontend-path pointed at a fixture and the marker is not in the response"
      fi
      assert_eq "devices/debug-api-status" "200" "$(http_status /api/status "${edge_port}")"
    else
      record_case "devices/debug-binary-starts" fail "never answered on ${edge_port}"
    fi
  else
    record_case "devices/debug-binary-starts" fail "could not start css-edge-dbg"
  fi
  stop_edge

  # --- the release build ignores it, and says so ---------------------------
  # Not a defect: it is what the cfg split means. Asserted so that the split
  # itself cannot be removed by accident -- if a release build ever started
  # honouring the flag, the embedded bundle would stop being what ships.
  if start_edge css-edge "${fixture}"; then
    if wait_for "css-edge (release)" 30 edge_ready "${edge_port}"; then
      record_case "devices/release-binary-starts" ok
      local served
      served="$(http_head / "${edge_port}")"
      if [[ ${served} == *"${marker}"* ]]; then
        record_case "devices/release-ignores-frontend-path" fail \
          "the release binary served the fixture; the include_dir! embedding is no longer what ships"
      else
        record_case "devices/release-ignores-frontend-path" ok
      fi

      # And what it does serve is a real bundle rather than build.rs's
      # placeholder. An empty embedding compiles cleanly and serves a page
      # saying the UI was not built -- which is a working binary with no
      # interface, and nothing else in this suite would notice.
      if [[ ${served} == *"UI not built"* ]]; then
        record_case "devices/release-embeds-a-real-bundle" fail \
          "css-edge is serving edge/build.rs's placeholder: frontend_edge was not built before cargo ran"
      elif [[ ${served} == *"<div id=\"app\">"* || ${served} == *"<script"* ]]; then
        record_case "devices/release-embeds-a-real-bundle" ok
      else
        record_case "devices/release-embeds-a-real-bundle" fail \
          "the embedded index.html is neither the placeholder nor a built bundle: ${served:0:200}"
      fi
      assert_eq "devices/release-api-status" "200" "$(http_status /api/status "${edge_port}")"
    else
      record_case "devices/release-binary-starts" fail "never answered on ${edge_port}"
    fi
  else
    record_case "devices/release-binary-starts" fail "could not start css-edge"
  fi
  stop_edge

  emit_junit devices "edge_port=${edge_port}"
}

edge_ready() { [[ "$(http_status /api/status "$1")" == "200" ]]; }

# ===========================================================================
# browser -- Tier 5, the real app against the fake API
# ===========================================================================
# Runs Playwright out of the pinned image, which carries its own browsers --
# which is why PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 is set everywhere else and why
# the package.json pin and the image tag have to agree. They do: 1.62.1.
#
# The fake is a Vite middleware, so this stage needs no database, no broker and
# no css-server. It is listed after the stack stages only because that is the
# order somebody reads a report in; it would run just as well first.
#
# Under --provision=external it is skipped with a reason rather than attempted:
# a CI runner has no browsers, and the GitHub workflow runs this in its own
# `browser-fake` job inside the same image. Naming that here means the skip is a
# statement about where the tier runs rather than a gap.
stage_browser() {
  cases_begin browser
  stack_paths

  if [[ ${PROVISION} == "external" ]]; then
    record_case "browser/runs-elsewhere" skip \
      "--provision=external has no browsers; CI runs this in its own browser-fake job inside the pinned Playwright image"
    emit_junit browser
    return 0
  fi

  # node_modules has to be the one e2e/build.sh installed, with the Playwright
  # package in it. Checked rather than assumed: without it `npx playwright`
  # downloads a *different* version into a container that already has browsers
  # for the pinned one, and the failure names a browser executable rather than a
  # missing dependency.
  if [[ ! -d "${ROOT}/frontend/node_modules/@playwright/test" ]]; then
    record_case "browser/playwright-installed" fail \
      "frontend/node_modules/@playwright/test is missing -- run e2e/build.sh"
    emit_junit browser
    return 1
  fi
  record_case "browser/playwright-installed" ok

  log "running the browser tier"
  local rc=0
  pm run --rm --network host \
    -v "${ROOT}/frontend:/app" \
    -w /app \
    -e CI=1 \
    -e PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    "${IMG_PLAYWRIGHT}" \
    npx playwright test --config playwright.config.ts \
    >"${OUT}/logs/browser.log" 2>&1 || rc=$?

  if [[ ${rc} -eq 0 ]]; then
    record_case "browser/playwright" ok
  else
    # The count, from Playwright's own summary line, so the report says how bad
    # rather than only that it was bad.
    local summary
    summary="$(grep -oE '[0-9]+ (failed|passed)' "${OUT}/logs/browser.log" | tr '\n' ' ' || true)"
    record_case "browser/playwright" fail \
      "exit ${rc}: ${summary:-see logs/browser.log}"
  fi

  # Playwright writes its own JUnit; copied in so the run's junit/ is complete
  # rather than having one stage's results somewhere else.
  if [[ -f "${ROOT}/frontend/test-results/playwright-junit.xml" ]]; then
    cp "${ROOT}/frontend/test-results/playwright-junit.xml" "${OUT}/junit/browser-playwright.xml"
    record_case "browser/results-collected" ok
  else
    record_case "browser/results-collected" fail \
      "Playwright wrote no JUnit; the run did not reach the reporter"
  fi

  emit_junit browser
}
# ===========================================================================
# logs -- what the server said that nobody was listening to
# ===========================================================================
# The cheapest oracle in the suite, and it exists because of a specific habit
# this codebase has: `let _ = state.db.create_audit_log(..)`. Discarding that
# result is the right call -- failing a user's request because an audit row
# would not insert is worse than losing the row -- but it means an audit write
# that violates a constraint produces no error anybody sees. The request
# succeeds, the caller is told so, and the event is simply never recorded.
#
# The same shape appears wherever a background task logs and carries on: the
# MQTT reconnect loop, the webhook dispatcher, the pages poller.
#
# So the run's own log is an oracle. Every ERROR line the server emitted is a
# failure of this stage unless it is on the list below, and every entry on that
# list carries the reason it is expected. That turns "the server logged
# something alarming and the suite went green" into a case with a name.
#
# What this does NOT do: judge WARN. The toolguard rejections are warnings and
# they are the suite deliberately sending bad credentials.
# Tier 10: the live browser audit.
#
# Runs the real application against the real server, over the world every stage
# before it has built. Separate from `browser` (Tier 5) because the tiers ask
# opposite questions: Tier 5 injects faults into a fake it controls and asserts
# the application copes; this injects nothing and asserts the server does not
# misbehave on its own data while the UI survives what it really returns.
#
# Placed after `browser` and before `logs` deliberately. It is the last thing to
# touch the server, so the ERROR lines `logs` reads include anything this
# provoked -- a 5xx the browser saw and the server logged is one finding
# reported twice rather than two half-findings.
stage_audit() {
  cases_begin audit
  stack_paths

  if [[ ${PROVISION} == "external" ]]; then
    record_case "audit/runs-elsewhere" skip \
      "--provision=external has no browsers; CI runs Tier 5 in its own Playwright job and this tier needs the full stack, which that job does not have"
    emit_junit audit
    return 0
  fi

  if ! tcp_open "${SERVER_PORT}"; then
    record_case "audit/stack-is-up" fail "css-server is not answering"
    emit_junit audit
    return 1
  fi
  record_case "audit/stack-is-up" ok

  if [[ ! -d "${ROOT}/frontend/node_modules/@playwright/test" ]]; then
    record_case "audit/playwright-installed" fail \
      "frontend/node_modules/@playwright/test is missing -- run e2e/build.sh"
    emit_junit audit
    return 1
  fi
  record_case "audit/playwright-installed" ok

  # Two origins for one server, and they are not interchangeable.
  #
  # CSS_BASE_URL is 127.0.0.1 because that is what the server binds and what
  # every other spec in tests/live uses. CSS_RP_ORIGIN is `localhost` because
  # the WebAuthn relying party is configured for a *domain* -- an IP literal
  # fails `Url::domain()` in `WebauthnBuilder::new` -- and a browser refuses an
  # rp_id that is not a suffix of the page's own domain, before the server is
  # ever contacted. So the passkey spec must load the page from the name the
  # relying party names, and it gets that name from here rather than guessing.
  #
  # Kept in step with `relying_party_origin` in e2e/stack-config.toml by hand;
  # server/tests/stack_config_parses.rs asserts that file's value, and
  # tests/live/passkey.spec.ts asserts the application actually answers here.
  log "running the live browser audit"
  local rc=0
  pm run --rm --network host \
    -v "${ROOT}/frontend:/app" \
    -w /app \
    -e CI=1 \
    -e PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    -e CSS_BASE_URL="http://127.0.0.1:${SERVER_PORT}" \
    -e CSS_RP_ORIGIN="http://localhost:${SERVER_PORT}" \
    "${IMG_PLAYWRIGHT}" \
    npx playwright test --config playwright.live.config.ts \
    >"${OUT}/logs/audit.log" 2>&1 || rc=$?

  if [[ ${rc} -eq 0 ]]; then
    record_case "audit/playwright" ok
  else
    local failed
    failed="$(grep -oE '[0-9]+ failed' "${OUT}/logs/audit.log" | head -1)"
    record_case "audit/playwright" fail \
      "${failed:-the audit run exited ${rc}}; see logs/audit.log"
  fi

  if [[ -f "${ROOT}/frontend/test-results/playwright-live-junit.xml" ]]; then
    cp "${ROOT}/frontend/test-results/playwright-live-junit.xml" "${OUT}/junit/audit-playwright.xml"
    record_case "audit/results-collected" ok
  else
    record_case "audit/results-collected" fail "playwright wrote no junit output"
  fi

  emit_junit audit
}

# Tier 11: human evidence.
#
# The one tier with no oracle, because the question -- would any of this make
# sense to a newcomer -- is about whether English written for a person does its
# job, and no assertion settles that.
#
# So it produces evidence and makes looking cheap. The journey driver records
# what a human would have been shown at each step; this renders it as prose and,
# more usefully, collects every distinct message the system produced with how
# often and to whom. A suite can prove a route answers 404. Only a reader can
# notice the 404 said "Requested resource not found" to somebody who mistyped a
# tool name, or that a message about a database encoding was shown to a member
# who cannot change one.
#
# It asserts almost nothing on purpose. `fuzz`, `logs` and `audit` already own
# the no-5xx assertion; a fourth would be a fourth place to exempt the same
# known finding.
stage_evidence() {
  cases_begin evidence
  stack_paths

  local src="${STACK_DIR}/journey-transcript.jsonl"
  if [[ ! -s ${src} ]]; then
    record_case "evidence/transcript-present" fail \
      "no journey transcript at ${src}; the journeys stage did not run or wrote nothing"
    emit_junit evidence
    return 1
  fi
  record_case "evidence/transcript-present" ok

  # Rendered with a host node where there is one -- the point of a
  # zero-dependency reader is that the evidence is readable on the machine
  # somebody is sitting at, including the FreeBSD workstation where css-server
  # cannot even be built. On a reaper guest there is no host node, so
  # run_reader_node falls back to the pinned node image; see its comment.
  if run_reader_node "${src}" \
    >"${OUT}/EVIDENCE.md" 2>"${OUT}/logs/evidence.log"; then
    record_case "evidence/rendered" ok "out/EVIDENCE.md"
  else
    record_case "evidence/rendered" fail "see logs/evidence.log"
    emit_junit evidence
    return 1
  fi

  # The count is the check. A transcript that renders but describes nothing is
  # the failure mode here -- the tier would produce a beautifully formatted
  # account of an empty run and report success.
  local steps
  steps="$(grep -cE '^\{' "${src}" || true)"
  if [[ ${steps:-0} -ge 5 ]]; then
    record_case "evidence/transcript-has-content" ok "${steps} step(s)"
  else
    record_case "evidence/transcript-has-content" fail \
      "only ${steps:-0} step(s) recorded; there is nothing for a person to read"
  fi

  # Surfaced as a case so the distinct-message count appears in the report
  # without anybody opening the file. Not asserted on: a run with more messages
  # is not worse than one with fewer.
  local msgs
  msgs="$(grep -cE '^  [0-9]{3}  x' "${OUT}/EVIDENCE.md" || true)"
  record_case "evidence/distinct-messages" ok "${msgs:-0} distinct message(s) shown to a person"

  emit_junit evidence
}

stage_logs() {
  cases_begin logs
  stack_paths
  collect_server_log

  local log="${OUT}/logs/css-server.log"
  if [[ ! -s ${log} ]]; then
    record_case "logs/server-log-present" fail \
      "no server log to read; every assertion below would pass over nothing"
    emit_junit logs
    return 1
  fi
  record_case "logs/server-log-present" ok

  # --- card codes must not be in the log at all (#107) ----------------------
  #
  # The claim #107 makes, asserted against the artifact rather than the source.
  # A source check can say no tracing macro interpolates a card today; only this
  # can say the file a CI run uploads, and that anyone reaching the container
  # host can read, does not contain the physical identifiers of the membership.
  #
  # Every plaintext code the cards stage issued, as recorded by the driver that
  # created them (`${STACK_DIR}/issued-card-codes.txt`). It used to be read back
  # from `user_cards.code`, but that column is gone (#108); the codes still
  # transit the server on every swipe, so the leak check still matters, and its
  # ground truth is now the driver rather than the DB the driver wrote to --
  # still "whatever the drivers happened to generate", not a hand-kept list.
  # Cards are not secrets -- a UID is readable by anyone standing nearby, by
  # design -- but a continuously generated, widely readable record of who was
  # where is a different thing from the card itself.
  local codes card_count leaked
  codes="$(sed '/^$/d' "${STACK_DIR}/issued-card-codes.txt" 2>/dev/null)"
  card_count="$(printf '%s\n' "${codes}" | sed '/^$/d' | wc -l | tr -d ' ')"

  if [[ ${card_count} -eq 0 ]]; then
    # Anti-vacuity, and the reason this is a failure rather than a skip: with no
    # cards there is nothing to find, and "found nothing" would read exactly
    # like "leaked nothing". The suite creates cards; none existing means an
    # earlier stage did not run, so this assertion is judging an empty set.
    record_case "logs/cards-exist-to-look-for" fail \
      "the cards stage recorded no issued codes (${STACK_DIR}/issued-card-codes.txt is empty or missing), so the leak check below would pass over nothing"
  else
    record_case "logs/cards-exist-to-look-for" ok

    # A positive control on the mechanism itself. If grep cannot find a string
    # that is definitely in this file, then finding no card codes means nothing.
    if grep -q 'Scan: resource=' "${log}"; then
      record_case "logs/the-leak-check-can-find-things" ok
    else
      record_case "logs/the-leak-check-can-find-things" fail \
        "the log has no 'Scan: resource=' line, so no swipe reached the server this run and the check below is vacuous"
    fi

    leaked=""
    while IFS= read -r code; do
      [[ -z ${code} ]] && continue
      if grep -qF -- "${code}" "${log}"; then
        leaked="${leaked} ${code}"
      fi
    done <<<"${codes}"

    if [[ -z ${leaked} ]]; then
      record_case "logs/no-card-code-in-the-server-log" ok
    else
      record_case "logs/no-card-code-in-the-server-log" fail \
        "card code(s) written to the server log in plaintext:${leaked}. This file is uploaded as a CI artifact and is readable by anyone who can reach the container host."
    fi
  fi

  # --- audit writes that failed silently -----------------------------------
  # Named separately from the general ERROR sweep because the consequence is
  # specific: this is the record of who did what, and it is the one thing a
  # cooperative cannot reconstruct afterwards.
  local audit_failures
  audit_failures="$(grep -c 'Failed to save audit log' "${log}" || true)"
  if [[ ${audit_failures} -eq 0 ]]; then
    record_case "logs/no-audit-write-was-swallowed" ok
  else
    record_case "logs/no-audit-write-was-swallowed" fail \
      "${audit_failures} audit write(s) failed and were discarded: $(grep -m 2 -o 'Failed to save audit log.*' "${log}" | tr '\n' ' ')"
  fi

  # --- everything else the server called an error --------------------------
  #
  # Each exemption covers one message and says why. A pattern broad enough to
  # cover two things covers the next real one too.
  # One entry, and the list is meant to stay short. Two others lived here until
  # the handlers behind them stopped logging a correct 404 at ERROR level --
  # which was the right fix, and is why they are deleted rather than kept as
  # permanent skips. An exemption nobody has to justify again is an exemption
  # that outlives its reason.
  # Empty, and that is the point: the server is expected to log no ERROR at all,
  # so any line here fails the stage.
  #
  # The last entry exempted 'Failed to insert device invite: character with byte
  # sequence' -- a device invite code is eight emoji and this suite's cluster is
  # LATIN1, so the row could not be written. #120 (#137) made invite codes
  # hex-at-rest, so the emoji never reach the database and the message became
  # impossible. The stage had been reporting it as a stale exemption on every run,
  # which is what that check is for; deleted rather than left, like the two before
  # it.
  local expected=()

  local unexpected=0 sample=''
  local line
  while IFS= read -r line; do
    local matched=0 pattern
    for pattern in "${expected[@]}"; do
      if [[ ${line} == *"${pattern}"* ]]; then
        matched=1
        break
      fi
    done
    if [[ ${matched} -eq 0 ]]; then
      unexpected=$((unexpected + 1))
      [[ -z ${sample} ]] && sample="${line}"
    fi
  done < <(grep 'ERROR' "${log}" || true)

  if [[ ${unexpected} -eq 0 ]]; then
    record_case "logs/no-unexpected-server-errors" ok
  else
    record_case "logs/no-unexpected-server-errors" fail \
      "${unexpected} ERROR line(s) the suite does not expect. First: ${sample:0:400}"
  fi

  # --- and the exemptions are not stale ------------------------------------
  # An exemption for a message that no longer appears is a claim about
  # behavior nobody is checking. It is removed, not left.
  # An exemption for a message that no longer appears is a claim about behavior
  # nobody is checking, so it is reported -- but as a skip rather than a
  # failure. These messages are produced by the fuzz tier reaching for things
  # that do not exist, and a short run legitimately may not reach them. A
  # failure here would make the stage's result depend on the fuzz iteration
  # count, which is exactly the kind of coupling that gets a check deleted.
  local pattern
  for pattern in "${expected[@]}"; do
    if grep -qF "${pattern}" "${log}"; then
      record_case "logs/exemption-still-needed: ${pattern:0:40}" ok
    else
      record_case "logs/exemption-still-needed: ${pattern:0:40}" skip \
        "exempted and did not occur in this run. If a full-length run does not \
produce it either, the exemption is stale and should be deleted."
    fi
  done

  emit_junit logs
}
# ===========================================================================
# devseed -- a usable login on a live instance, for development only.
#
# Deliberately NOT in STAGES_ALL or STAGES_DEFAULT. Only one address grants
# admin (`[initial_setup] setup_admin_email`), and only the first caller to
# register it gets the role -- so a battery run that had already seeded would
# hand `adminAccount()` in drivers/lib.mjs an address it cannot claim and
# cannot sign into, and the contract tier would fail for a reason that was the
# fixture's. Reachable through `--only ...,devseed` and nowhere else.
#
# The account is created through the shipping register endpoint, not SQL. That
# is the same rule the battery follows: if registration is broken, seeding must
# fail rather than paper over it with an INSERT.
# Create one tool. Prints its id, or nothing.
#
# `grep -o` rather than a JSON parser because preflight asserts there is no jq
# and no python3 on the runner, deliberately -- the suite may not quietly
# acquire a dependency the next template gap would hide. The id is the first
# "id" in the body: the envelope is {"success":..,"data":{"id":..}}, and `id` is
# the first field of the Tool struct.
devseed_tool() { # devseed_tool <base> <token> <name> <category> <location>
  local base="$1" token="$2" name="$3" category="$4" location="$5"
  curl -s -X POST "${base}/api/tools" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d "{\"name\":\"${name}\",\"category\":\"${category}\",\"location\":\"${location}\",\"requires_training\":true}" \
    | grep -o '"id":"[^"]*"' | head -1 | sed 's/.*:"//; s/"$//'
}

# Create one training step. Returns non-zero unless the server said success.
devseed_step() { # devseed_step <base> <token> <tool_id> <n> <name> <url> <self>
  local base="$1" token="$2" tool_id="$3" n="$4" name="$5" url="$6" self="$7"
  local materials=""
  [[ -n ${url} ]] && materials=",\"training_materials_url\":\"${url}\""
  curl -s -X POST "${base}/api/training/steps" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d "{\"tool_id\":\"${tool_id}\",\"step_number\":${n},\"step_name\":\"${name}\",\"self_attestable\":${self}${materials}}" \
    | grep -q '"success":true'
}

stage_devseed() {
  cases_begin devseed
  stack_paths

  if ! server_ready; then
    record_case "devseed/stack-is-up" fail "css-server is not answering; run the up stage first"
    emit_junit devseed
    return 1
  fi
  record_case "devseed/stack-is-up" ok

  local user="${CSS_DEV_ADMIN_USER:-admin}"
  # The same password drivers/lib.mjs uses, because both register the one
  # address `[initial_setup]` grants admin to and only the first of them gets to
  # choose. Duplicated deliberately rather than plumbed through an environment
  # variable: shell and node share no constant, and a variable one side forgot
  # to export would surface as a 401 three stages downstream with nothing
  # pointing back here. `checks/tests/devseed_agrees_with_the_battery_fixtures.rs`
  # asserts the two literals still match, which is what makes the duplication a
  # check rather than a liability.
  local pass="${CSS_DEV_ADMIN_PASS:-e2e-password-1234}"
  local mail
  # The address the config grants admin to. Read from the generated config
  # rather than restated here: two copies of this would drift and the failure
  # would be a member account that looks like an admin bug.
  mail="$(awk -F'"' '/^setup_admin_email/ {print $2; exit}' "${STACK_DIR}/config.toml")"
  if [[ -z ${mail} ]]; then
    record_case "devseed/admin-address" fail "no setup_admin_email in the generated config"
    emit_junit devseed
    return 1
  fi
  record_case "devseed/admin-address" ok "${mail}"

  local base="http://127.0.0.1:${SERVER_PORT}"
  local body code
  body="$(curl -s -o "${OUT}/devseed-register.json" -w '%{http_code}' \
    -X POST "${base}/api/auth/register" \
    -H 'Content-Type: application/json' \
    -d "{\"username\":\"${user}\",\"email\":\"${mail}\",\"password\":\"${pass}\",\"full_name\":\"Dev Admin\"}" || echo 000)"
  code="${body}"

  if [[ ${code} == "201" || ${code} == "200" ]]; then
    record_case "devseed/registered" ok "${user}"
  elif [[ ${code} == "409" ]]; then
    # The setup address is already claimed -- by the contract tier, which runs
    # before this stage and registers it to assert that the FIRST registration
    # there is granted admin, or by an earlier devseed on the same database.
    #
    # Adopt that account rather than compete for it. `[initial_setup]` grants
    # admin once per database and the contract tier exists to prove it happens;
    # a fixture that consumed the one-shot would not merely inconvenience the
    # drivers, it would delete an assertion. Signing in by address rather than
    # by username is what makes adoption possible: whoever holds the address is
    # the admin, whatever they happen to be called.
    user="${mail}"
    record_case "devseed/registered" ok "adopting the existing admin at ${mail}"
  else
    record_case "devseed/registered" fail "register -> ${code}: $(head -c 300 "${OUT}/devseed-register.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  # The account is only useful if it can sign in and is actually an admin.
  # Asserting the role is the point: a seed that silently produced a member
  # would look fine until the first admin page 403s.
  code="$(curl -s -o "${OUT}/devseed-login.json" -w '%{http_code}' \
    -X POST "${base}/api/auth/login" \
    -H 'Content-Type: application/json' \
    -d "{\"username_or_email\":\"${user}\",\"password\":\"${pass}\"}" || echo 000)"
  if [[ ${code} != "200" ]]; then
    record_case "devseed/login" fail "login as ${user} -> ${code}: $(head -c 300 "${OUT}/devseed-login.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi
  record_case "devseed/login" ok

  # The role name is read out and compared, rather than grepped for as a
  # literal. Both are equally strict; only one of them says what went wrong.
  #
  # This check asserted `"role":"Admin"` until the rbac_taxonomy migration
  # renamed the roles to lowercase, at which point devlive stopped working and
  # nobody found out -- `devseed` is not in STAGES_DEFAULT, so the battery never
  # runs it. What the stage reported was "setup_admin_email may not match",
  # which is a true statement about a cause that was not the cause.
  local seen_role
  seen_role="$(grep -o '"role":[[:space:]]*"[^"]*"' "${OUT}/devseed-login.json" 2>/dev/null \
    | head -1 | sed 's/.*"\([^"]*\)"$/\1/')"
  if [[ ${seen_role} == "admin" ]]; then
    record_case "devseed/is-admin" ok
  else
    record_case "devseed/is-admin" fail \
      "signed in as ${mail} but the primary role is '${seen_role:-<none>}', not 'admin' -- either setup_admin_email does not match, or the role vocabulary moved again (see server/migrations/*_rbac_taxonomy)"
    emit_junit devseed
    return 1
  fi

  # A small inventory, so the instance comes up with something on it rather
  # than an empty database somebody fills by hand every time.
  #
  # Step 1 of each tool is self-service -- what issue #2 added -- and is the
  # only way to see the member-facing half without a second account. Step 2 is
  # instructor-led, so the tool stays gated after the box is ticked: a member
  # who confirms the reading is not thereby cleared for the machine, and that
  # distinction is the thing most worth being able to see.
  local token
  token="$(sed -n 's/.*"token":"\([^"]*\)".*/\1/p' "${OUT}/devseed-login.json" | head -1)"
  if [[ -z ${token} ]]; then
    record_case "devseed/token" fail "signed in, but no token in the response body"
    emit_junit devseed
    return 1
  fi
  record_case "devseed/token" ok

  local tools_made=0 steps_made=0 name category location doc tool_id
  while IFS='|' read -r name category location doc; do
    [[ -z ${name} ]] && continue
    tool_id="$(devseed_tool "${base}" "${token}" "${name}" "${category}" "${location}")"
    if [[ -z ${tool_id} ]]; then
      record_case "devseed/tool" fail "creating ${name} returned no id"
      continue
    fi
    tools_made=$((tools_made + 1))

    if devseed_step "${base}" "${token}" "${tool_id}" 1 \
      "I have read the safety documentation" "${doc}" true; then
      steps_made=$((steps_made + 1))
    else
      record_case "devseed/step" fail "self-service step rejected for ${name}"
    fi

    if devseed_step "${base}" "${token}" "${tool_id}" 2 \
      "Supervised first use" "" false; then
      steps_made=$((steps_made + 1))
    else
      record_case "devseed/step" fail "instructor-led step rejected for ${name}"
    fi
  done <<'INVENTORY'
Lathe|metalworking|Metal Shop|/wiki/safety/lathe
Table saw|woodworking|Wood Shop|/wiki/safety/table-saw
Laser cutter|laser_cutting|Laser Bay|/wiki/safety/laser-cutter
MIG welder|welding|Weld Bay|https://example.invalid/welding.pdf
Bench grinder|metalworking|Metal Shop|/wiki/safety/grinder
INVENTORY

  # Asserted, not assumed. A seed that silently created nothing leaves an
  # instance that looks like the feature is missing.
  #
  # Exact counts, which assumes an empty database. That holds because `run`
  # rolls back to the pristine snapshot before every session, unlike the
  # registration above, which tolerates a 409 because the admin address is
  # claimed once per cluster rather than once per run.
  if [[ ${tools_made} -eq 5 && ${steps_made} -eq 10 ]]; then
    record_case "devseed/inventory" ok "${tools_made} tool(s), ${steps_made} step(s)"
  else
    record_case "devseed/inventory" fail \
      "expected 5 tools and 10 steps, got ${tools_made} and ${steps_made}"
    emit_junit devseed
    return 1
  fi

  # ── A firmware fixture ───────────────────────────────────────────────────
  #
  # The five tools above all require training, which is right for exercising
  # the member-facing flow and useless for exercising a ToolGuard: every
  # tool-on against them answers "Training required". This tool has no training
  # steps and does not require them, so the seeded card actually turns it on --
  # which is the only reason to seed a card at all.
  #
  # The values are fixed rather than generated. A firmware developer types them
  # into a device config; a fresh random id on every bring-up would mean editing
  # that file every morning. See FIRMWARE.md.
  local fw_external_id="dev-tool-01"
  local fw_card="DEVCARD01"
  local fw_user="devmember"
  local fw_mail="devmember@example.invalid"

  local fw_tool_id
  fw_tool_id="$(curl -s -X POST "${base}/api/tools" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d "{\"name\":\"Firmware Test Rig\",\"category\":\"other\",\"location\":\"Bench\",\"requires_training\":false,\"external_id\":\"${fw_external_id}\"}" \
    | grep -o '"id":"[^"]*"' | head -1 | sed 's/.*:"//; s/"$//')"
  if [[ -n ${fw_tool_id} ]]; then
    record_case "devseed/firmware-tool" ok "${fw_external_id}"
  else
    record_case "devseed/firmware-tool" fail "could not create the firmware fixture tool"
    emit_junit devseed
    return 1
  fi

  local fw_user_id
  code="$(curl -s -o "${OUT}/devseed-member.json" -w '%{http_code}' \
    -X POST "${base}/api/auth/register" \
    -H 'Content-Type: application/json' \
    -d "{\"username\":\"${fw_user}\",\"email\":\"${fw_mail}\",\"password\":\"${pass}\",\"full_name\":\"Dev Member\"}" || echo 000)"
  fw_user_id="$(grep -o '"id":"[^"]*"' "${OUT}/devseed-member.json" 2>/dev/null \
    | head -1 | sed 's/.*:"//; s/"$//')"
  if [[ ${code} == "201" || ${code} == "200" ]] && [[ -n ${fw_user_id} ]]; then
    record_case "devseed/firmware-member" ok "${fw_user}"
  else
    record_case "devseed/firmware-member" fail \
      "register ${fw_user} -> ${code}: $(head -c 300 "${OUT}/devseed-member.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  code="$(curl -s -o "${OUT}/devseed-card.json" -w '%{http_code}' \
    -X POST "${base}/api/cards/user/${fw_user_id}" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d "{\"code\":\"${fw_card}\"}" || echo 000)"
  if [[ ${code} == "201" || ${code} == "200" ]]; then
    record_case "devseed/firmware-card" ok "${fw_card}"
  else
    record_case "devseed/firmware-card" fail \
      "issue card -> ${code}: $(head -c 300 "${OUT}/devseed-card.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  # An unclaimed invite, so the registration handshake can be exercised end to
  # end rather than described. Long-lived because a development instance is
  # brought up in the morning and used all day.
  local fw_invite
  curl -s -o "${OUT}/devseed-invite.json" -X POST "${base}/api/admin/devices/invite" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d '{"expires_in_hours":720}' >/dev/null 2>&1
  fw_invite="$(grep -o '"device_code":"[^"]*"' "${OUT}/devseed-invite.json" 2>/dev/null \
    | head -1 | sed 's/.*:"//; s/"$//')"
  if [[ -n ${fw_invite} ]]; then
    record_case "devseed/firmware-invite" ok
  elif grep -q 'require a UTF-8 database' "${OUT}/devseed-invite.json" 2>/dev/null; then
    # Defensive only: since #120 (#137) invite codes are stored hex-at-rest, so a
    # non-Unicode cluster can hold one and this branch should be unreachable. Kept
    # because reaching it would mean that regressed, and a skip naming the reason
    # beats a bare empty response.
    #
    # The devlive profile sets CSS_E2E_DB_ENCODING=UTF8 precisely so this does
    # not happen on the instance firmware developers are told to use; reaching
    # here means devseed was run against some other cluster.
    fw_invite=""
    record_case "devseed/firmware-invite" skip \
      "this cluster cannot store an eight-emoji invite code; bring the instance up with --profile devlive, or issue an invite from Admin -> Devices"
  else
    # The body, not a guess at it. The is-admin check in this same stage spent
    # a release reporting a cause that was not the cause.
    record_case "devseed/firmware-invite" fail \
      "no device_code in the invite response: $(head -c 300 "${OUT}/devseed-invite.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  # Proved by using it, not by trusting that the rows went in. A fixture that
  # exists but cannot turn a tool on is a fixture that costs somebody a morning
  # of debugging firmware against a platform that was never going to answer.
  #
  # This doubles as a live check that the protocol behaves the way FIRMWARE.md
  # says it does: a denial is a 200 carrying tool_on false, so asserting on the
  # body rather than the status code is the assertion that means anything.
  # #101 slice 6: a tool operation authenticates as a device BOUND to that tool.
  # The seed registers its own device for this -- a second invite, so the one
  # logged for a firmware developer below stays unspent -- and binds it in the
  # `power` role, which is what a metered tool would additionally require.
  local fw_seed_code fw_dev_id fw_dev_token
  fw_seed_code="$(curl -s -X POST "${base}/api/admin/devices/invite" \
    -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d '{"expires_in_hours":24}' \
    | grep -o '"device_code":"[^"]*"' | head -1 | sed 's/.*:"//; s/"$//')"
  curl -s -o "${OUT}/devseed-device.json" \
    -X POST -H 'Content-Type: application/json' \
    -d "{\"device_code\":\"${fw_seed_code}\",\"name\":\"devseed-rig-plug\",\"capabilities\":{\"roles\":[\"power\"]},\"mac_address\":\"02:00:00:00:de:01\",\"software_version\":\"0.0.0-devseed\",\"platform\":\"linux\"}" \
    "${base}/api/devices/register" >/dev/null 2>&1
  fw_dev_id="$(grep -o '"device_id":"[^"]*"' "${OUT}/devseed-device.json" | head -1 | sed 's/.*:"//; s/"$//')"
  fw_dev_token="$(grep -o '"auth_token":"[^"]*"' "${OUT}/devseed-device.json" | head -1 | sed 's/.*:"//; s/"$//')"
  if [[ -z ${fw_dev_token} ]]; then
    record_case "devseed/firmware-device" fail \
      "could not register the fixture's device: $(head -c 300 "${OUT}/devseed-device.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi
  curl -s -o "${OUT}/devseed-binding.json" \
    -X POST -H 'Content-Type: application/json' \
    -H "Authorization: Bearer ${token}" \
    -d "{\"resource_id\":\"${fw_tool_id}\",\"device_id\":\"${fw_dev_id}\",\"role\":\"power\",\"name\":\"devseed rig plug\"}" \
    "${base}/api/admin/device-bindings" >/dev/null 2>&1
  if grep -q '"success":true' "${OUT}/devseed-binding.json" 2>/dev/null; then
    record_case "devseed/firmware-device" ok "${fw_dev_id}"
  else
    record_case "devseed/firmware-device" fail \
      "could not bind the fixture's device to the tool: $(head -c 300 "${OUT}/devseed-binding.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  curl -s -o "${OUT}/devseed-toolon.json" \
    -X POST -H "Content-Type: application/json" \
    -H "Authorization: Bearer ${fw_dev_token}" \
    -d "{\"card\":\"${fw_card}\"}" \
    "${base}/api/resources/${fw_external_id}/scan" >/dev/null 2>&1
  if grep -q '"authorized":true' "${OUT}/devseed-toolon.json" 2>/dev/null; then
    record_case "devseed/firmware-tool-on-works" ok
  else
    record_case "devseed/firmware-tool-on-works" fail \
      "the seeded card did not turn the seeded tool on: $(head -c 300 "${OUT}/devseed-toolon.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  # And put it back, so the instance starts idle rather than with a tool stuck
  # in use by the seed that was meant to make it usable.
  curl -s -o "${OUT}/devseed-tooloff.json" \
    -X POST -H "Content-Type: application/json" \
    -H "Authorization: Bearer ${fw_dev_token}" \
    -d "{\"card\":\"${fw_card}\"}" \
    "${base}/api/resources/${fw_external_id}/stop" >/dev/null 2>&1
  if grep -q '"status":"ok"' "${OUT}/devseed-tooloff.json" 2>/dev/null; then
    record_case "devseed/firmware-tool-off-works" ok
  else
    record_case "devseed/firmware-tool-off-works" fail \
      "the seeded tool did not return to idle: $(head -c 300 "${OUT}/devseed-tooloff.json" 2>/dev/null)"
    emit_junit devseed
    return 1
  fi

  log ""
  log "  dev instance ready:  http://${STACK_HOST}:${SERVER_PORT}"
  log "  sign in:             ${user} / ${pass}"
  log "  seeded:              ${tools_made} tools, ${steps_made} training steps"
  log ""
  log "  firmware fixture (see FIRMWARE.md):"
  log "    tool_id:           ${fw_external_id}"
  log "    device token:      ${fw_dev_token}"
  log "    card:              ${fw_card}"
  log "    member sign-in:    ${fw_user} / ${pass}"
  log "    device invite:     ${fw_invite:-<none: this cluster cannot store one>}"
  log ""
  log "  tear down:           reaper down"
  log ""

  emit_junit devseed
}
# ===========================================================================
stage_down() {
  cases_begin down
  stack_paths
  collect_stack_logs
  stop_server
  stop_edge
  stop_mosquitto
  stop_smtp_sink
  stop_groupsio_sink
  stop_stripe_sink
  stack_rm_quiet
  record_case "down/torn-down" ok
  emit_junit down
}
# ===========================================================================
# Driver
# ===========================================================================
log "stages: ${STAGES}"
log "provision: ${PROVISION}${ENGINE:+ (engine: ${ENGINE})}"
log "results: ${OUT}"

for stage in ${STAGES//,/ }; do
  stage_banner "${stage}"
  if "stage_${stage}"; then
    :
  else
    FAILED_STAGES="${FAILED_STAGES} ${stage}"
  fi
done

# ---------------------------------------------------------------------------
# SUMMARY.md -- the human-facing report
# ---------------------------------------------------------------------------
# Written last, and written whatever happened. It is what somebody reads when
# they were not watching, so it has to answer three questions without them
# opening anything else: what ran, what did not run *and why*, and what this
# run is not claiming.
#
# The per-case detail is in junit/ and the server's own words are in logs/.
# This is the index.
{
  echo "# e2e run summary"
  echo
  echo "- finished:  $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "- requested: ${STAGES}"
  echo "- available: ${STAGES_ALL}"
  echo "- provision: ${PROVISION}${ENGINE:+ (engine: ${ENGINE})}"
  echo "- cluster:   ${PG_ENCODING}, lc_collate=C, lc_ctype=C, TZ=${STACK_TZ}"
  echo

  if [[ -n ${FAILED_STAGES} ]]; then
    echo "## FAILED:${FAILED_STAGES}"
  else
    echo "## All requested stages passed."
  fi
  echo

  # --- per-stage counts, from the JUnit this run actually wrote -------------
  # Read back rather than accumulated in a variable, so the summary describes
  # the files that exist rather than what the driver believes it did.
  echo "## Stages"
  echo
  echo "| Stage | Cases | Failures | Skipped |"
  echo "|---|---|---|---|"
  local_stage=""
  for local_stage in ${STAGES//,/ }; do
    xml="${OUT}/junit/${local_stage}.xml"
    if [[ -f ${xml} ]]; then
      counts="$(sed -n 's/.*tests="\([0-9]*\)".*failures="\([0-9]*\)".*skipped="\([0-9]*\)".*/\1 | \2 | \3/p' "${xml}" | head -1)"
      echo "| ${local_stage} | ${counts:-? | ? | ?} |"
    else
      echo "| ${local_stage} | (no JUnit written -- the stage died before emitting one) | | |"
    fi
  done
  echo

  # --- seeds ---------------------------------------------------------------
  echo "## Replay"
  echo
  if [[ -s "${STACK_DIR:-}/fuzz-seed.txt" ]]; then
    seed="$(cat "${STACK_DIR}/fuzz-seed.txt")"
    echo "    CSS_FUZZ_SEED=${seed} ./e2e/run.sh --provision=${PROVISION} --only up,fuzz"
    echo
    echo "The seed reproduces the *sequence of choices*, not the run: entity ids"
    echo "differ between runs, so a replay follows a similar path rather than an"
    echo "identical one. Every finding in stack/fuzz-findings.json carries its"
    echo "whole request verbatim, which needs no replay at all."
  else
    echo "No fuzz seed recorded -- the fuzz stage did not run."
  fi
  echo

  # --- what this run is not claiming ---------------------------------------
  echo "## Narrowings in force"
  echo
  echo "- The WebAuthn ceremonies are completed against Chromium's virtual"
  echo "  authenticator, not against hardware. The keys, signatures and CTAP2"
  echo "  responses are real and webauthn-rs verifies them as it does in"
  echo "  production; what is simulated is the device. So this proves the server"
  echo "  accepts a conformant authenticator, not that any particular YubiKey or"
  echo "  platform authenticator behaves conformantly."
  # Not "!= UTF8". SQL_ASCII stores the eight-emoji code's bytes verbatim
  # (device_code is VARCHAR(64), wide enough byte-counted), so the invite race
  # runs there as on UTF-8; only LATIN1 and other non-Unicode encodings cannot
  # represent the code and assert the finding instead. Printing this narrowing on
  # SQL_ASCII would claim a coverage gap that is not in force.
  if [[ ${PG_ENCODING} != "UTF8" && ${PG_ENCODING} != "SQL_ASCII" ]]; then
    echo "- The invite-redemption race was NOT exercised: a device invite code is"
    echo "  eight emoji and this cluster (${PG_ENCODING}) cannot store one. The"
    echo "  finding is asserted instead. To exercise the race itself:"
    echo "  reaper test --profile utf8, or CSS_E2E_DB_ENCODING=UTF8 when running"
    echo "  e2e/run.sh directly. Setting that variable on the workstation does"
    echo "  NOT reach a reaper run -- run.cmd expands in the guest's shell."
  fi
  if [[ ${PROVISION} == "external" ]]; then
    echo "- --provision=external: postgres and the container images are the"
    echo "  caller's. The engine checks in preflight are skipped, because there"
    echo "  is no engine to check."
  fi
  echo "- Assertions named findings/... pin a known defect in place rather"
  echo "  than asserting correct behavior. They FAIL when the defect is fixed,"
  echo "  which is when they should be read and deleted. TESTING.md \S8 lists them."
  echo
  echo "## Where to look"
  echo
  echo "- junit/<stage>.xml  -- every case, written in a trap so a stage that"
  echo "                        died still leaves the failures it had"
  echo "- logs/              -- the components' own words, which is what a"
  echo "                        human reading a failure actually wants"
  echo "- e2e.log            -- the whole run"
  echo "- RUN.txt            -- which artifacts belong to *this* run"
} >"${OUT}/SUMMARY.md"

if [[ -n ${FAILED_STAGES} ]]; then
  die "failed stages:${FAILED_STAGES}"
fi
log "all requested stages passed"
