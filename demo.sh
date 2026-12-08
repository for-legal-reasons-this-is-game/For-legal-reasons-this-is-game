#!/usr/bin/env bash
# Makes some players and has them trade, a lot, on the markets that are already there (`make up`
# seeds them). It creates no assets and no markets. Everything goes through the public API (and
# Keycloak's admin API for the players), the same way the website does it.
#
#   ./demo.sh            set up the players, then trade for 60 rounds (a round is every market)
#   ./demo.sh 200        the same, for 200 rounds
#   ./demo.sh --live     the same, then keep trading until you press Ctrl-C
#   make demo            same as ./demo.sh
#
# Needs the stack up and seeded (`make`), curl, python3 and kubectl. Safe to run again: players and
# accounts that exist are reused, and each account is only funded once.
#
# Players:            whale  ace  maverick  rookie   (password: PLAYER_PASSWORD in .env)
# The house (admin):  e2e-admin                      (password: E2E_ADMIN_PASSWORD in .env)
set -euo pipefail
cd "$(dirname "$0")"

BASE="${BASE:-https://localhost:8443}"
KC="${KC:-https://keycloak.localhost:8443}"
CA="${CA:-$HOME/transcendence-notes/local-ca.crt}"
# the passwords of the accounts it logs in as
[ -f .env ] || { echo "demo: no .env. Is the stack up? (make)" >&2; exit 1; }
E2E_ADMIN_PASSWORD="$(sed -n 's/^E2E_ADMIN_PASSWORD=//p' .env)"
PLAYER_PASSWORD="$(sed -n 's/^PLAYER_PASSWORD=//p' .env)"
[ -n "$E2E_ADMIN_PASSWORD" ] && [ -n "$PLAYER_PASSWORD" ] || { echo "demo: .env has no passwords. Add them from .env.example" >&2; exit 1; }
PLAYERS="whale ace maverick rookie"
ADMIN_USER="e2e-admin"
ADMIN_PASSWORD="$E2E_ADMIN_PASSWORD"
ROUNDS=60
LIVE=0
case "${1:-}" in
  "") ;;
  --live) LIVE=1 ;;
  *[!0-9]*) echo "usage: $0 [rounds | --live]" >&2; exit 2 ;;
  *) ROUNDS="$1" ;;
esac

for tool in curl python3 kubectl; do
  command -v "$tool" >/dev/null || { echo "demo: $tool is needed" >&2; exit 1; }
done
[ -f "$CA" ] || { echo "demo: $CA not found. Is the stack up? (make)" >&2; exit 1; }

C=(curl -s --max-time 30 --cacert "$CA" --resolve "keycloak.localhost:8443:127.0.0.1")
redirect_of() { "${C[@]}" -o /dev/null -w '%{redirect_url}' "$@"; }

if [ "$("${C[@]}" -o /dev/null -w '%{http_code}' "$BASE/api/v1/markets" || true)" != "200" ]; then
  echo "demo: $BASE/api/v1/markets does not answer. Is the stack up (make)?" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# --- players in Keycloak -------------------------------------------------------------------------
echo "==> players"
KC_ADMIN_PASSWORD="$(kubectl -n keycloak get secret keycloak-admin-credentials \
  -o jsonpath='{.data.KC_BOOTSTRAP_ADMIN_PASSWORD}' | base64 -d)"
TOKEN="$("${C[@]}" -d grant_type=password -d client_id=admin-cli -d username=admin \
  --data-urlencode "password=$KC_ADMIN_PASSWORD" "$KC/realms/master/protocol/openid-connect/token" |
  python3 -c 'import sys,json; print(json.load(sys.stdin)["access_token"])')"
kc() { "${C[@]}" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' "$@"; }

ROLE="$(kc "$KC/admin/realms/e2e/roles/user")"
for u in $PLAYERS; do
  # 201 created, 409 already there: both fine
  kc -o /dev/null -X POST "$KC/admin/realms/e2e/users" -d "{\"username\":\"$u\",\"enabled\":true,\
\"emailVerified\":true,\"email\":\"$u@example.com\",\"firstName\":\"$u\",\"lastName\":\"Player\",\
\"credentials\":[{\"type\":\"password\",\"value\":\"$PLAYER_PASSWORD\",\"temporary\":false}]}"
  id="$(kc "$KC/admin/realms/e2e/users?username=$u&exact=true" |
    python3 -c 'import sys,json; print(json.load(sys.stdin)[0]["id"])')"
  kc -o /dev/null -X POST "$KC/admin/realms/e2e/users/$id/role-mappings/realm" -d "[$ROLE]"
  echo "    $u"
done

# --- log everyone in the way a browser does, keeping the session cookies in $WORK -----------------
login() { # login <user> <password>
  local u="$1" p="$2" bj="$WORK/jar-$1" kj="$WORK/kc-$1" auth_url page action cb
  auth_url="$(redirect_of -c "$bj" "$BASE/api/v1/auth/login")"
  page="$("${C[@]}" -c "$kj" -b "$kj" "$auth_url")"
  action="$(printf '%s' "$page" | grep -o 'action="[^"]*"' | head -1 | sed 's/^action="//; s/"$//; s/&amp;/\&/g')"
  [ -n "$action" ] || { echo "demo: Keycloak login form not found for $u" >&2; exit 1; }
  cb="$(redirect_of -c "$kj" -b "$kj" --data-urlencode "username=$u" --data-urlencode "password=$p" \
    --data-urlencode "credentialId=" "$action")"
  case "$cb" in *"/auth/callback"*) ;; *) echo "demo: login refused for $u" >&2; exit 1 ;; esac
  "${C[@]}" -o /dev/null -c "$bj" -b "$bj" "$cb"
}
echo "==> logging in"
login "$ADMIN_USER" "$ADMIN_PASSWORD"
for u in $PLAYERS; do login "$u" "$PLAYER_PASSWORD"; done

# --- everything else is API calls ----------------------------------------------------------------
export BASE CA WORK PLAYERS ADMIN_USER ROUNDS LIVE

python3 - <<'PY'
import json, os, random, subprocess, sys, time, uuid
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal, ROUND_DOWN

BASE, CA, WORK = os.environ["BASE"], os.environ["CA"], os.environ["WORK"]
ADMIN, PLAYERS = os.environ["ADMIN_USER"], os.environ["PLAYERS"].split()
ROUNDS, LIVE = int(os.environ["ROUNDS"]), os.environ["LIVE"] == "1"

BIG = ["whale", "ace", "maverick"]
# in EUR: how much of it a player gets, and how much of each market's asset
FUNDS = {u: (100_000, 15_000) for u in BIG}
FUNDS["rookie"] = (2_000, 200)
SIZE = Decimal("0.0001")  # every order quantity has 4 decimals


def uuid7():
    b = bytearray(int(time.time() * 1000).to_bytes(6, "big") + os.urandom(10))
    b[6] = (b[6] & 0x0F) | 0x70
    b[8] = (b[8] & 0x3F) | 0x80
    return str(uuid.UUID(bytes=bytes(b)))


def api(user, method, path, body=None):
    # Origin is checked on every request that changes something.
    cmd = ["curl", "-s", "--max-time", "30", "--cacert", CA, "-b", f"{WORK}/jar-{user}",
           "-w", "\n%{http_code}", "-X", method, "-H", f"Origin: {BASE}"]
    if body is not None:
        cmd += ["-H", "Content-Type: application/json", "-d", json.dumps(body)]
    out = subprocess.run(cmd + [BASE + "/api/v1" + path], capture_output=True, text=True).stdout
    text, _, code = out.rpartition("\n")
    try:
        data = json.loads(text) if text else None
    except ValueError:
        data = text
    return int(code or 0), data


def must(res, what):
    code, data = res
    if not 200 <= code < 300:
        sys.exit(f"demo: {what} failed (HTTP {code}) {data if data else ''}")
    return data


# --- the markets that are there ------------------------------------------------------------------
markets = {m["symbol"]: m for m in must(api(ADMIN, "GET", "/markets"), "listing markets")
           if m["status"] == "trading"}
price = {}
for sym in list(markets):
    ticker = must(api(ADMIN, "GET", f"/markets/{sym}/ticker"), f"reading {sym}")
    if ticker["last_price"]:
        price[sym] = float(ticker["last_price"])
    else:
        del markets[sym]  # never traded, so there is no price to start from
if not markets:
    sys.exit("demo: there is no open market with a price. Run `make seed` first.")
print(f"==> {len(markets)} markets")

# --- accounts and money --------------------------------------------------------------------------
print("==> wallets")
# every asset a market uses, and what one of it is worth in the quote currency
assets = {}
for sym, m in markets.items():
    assets[m["quote_asset"]["symbol"]] = Decimal(1)
for sym, m in markets.items():
    assets[m["base_asset"]["symbol"]] = Decimal(str(price[sym]))
quotes = {m["quote_asset"]["symbol"] for m in markets.values()}
ledger_symbol = {l["ledger_id"]: l["symbol"] for l in must(api(ADMIN, "GET", "/ledgers"), "listing assets")}


def accounts_of(user):
    page = must(api(user, "GET", f"/users/{user_id[user]}/accounts?limit=100"), f"listing {user}'s accounts")
    return {ledger_symbol[a["account_ledger_id"]]: a for a in page["items"]}


def deposit(user, symbol, account, amount):
    # one key per account, so an account is funded once. Running this again answers 200 for the same
    # amount, or 409 when the price (and so the amount) has moved since: either way it has its money
    key = str(uuid.uuid5(uuid.UUID(account), "demo0"))
    for _ in range(15):
        code, data = api(ADMIN, "POST", f"/accounts/{account}/deposit",
                         {"idempotency_key": key, "amount": str(amount)})
        if code in (200, 201, 409):
            return
        time.sleep(1.5)
    sys.exit(f"demo: funding {user}'s {symbol} failed (HTTP {code}) {data if data else ''}")


user_id = {u: must(api(u, "GET", "/auth/me"), f"reading {u}")["user_id"] for u in PLAYERS}
account = {}
for u in PLAYERS:
    have = accounts_of(u)
    for symbol in assets:
        if symbol not in have:
            must(api(u, "POST", f"/users/{user_id[u]}/accounts",
                     {"name": f"{u} {symbol}", "ledger_symbol": symbol}), f"opening {u}'s {symbol} account")
    for _ in range(30):  # an account takes a moment to become active
        have = accounts_of(u)
        if all(have[s]["account_status"] == "active" for s in assets):
            break
        time.sleep(2)
    else:
        sys.exit(f"demo: {u}'s accounts never became active")
    account[u] = {s: have[s]["account_id"] for s in assets}
    money, each = FUNDS[u]
    for symbol, worth in assets.items():
        amount = Decimal(money) if symbol in quotes else (each / worth).quantize(SIZE, ROUND_DOWN)
        deposit(u, symbol, account[u][symbol], amount)
    print("   ", u)

# --- trades --------------------------------------------------------------------------------------
start = dict(price)
trend = {s: 0.0 for s in markets}


def place(user, sym, side, value, px):
    """A limit order worth about `value`. True if it was taken."""
    m = markets[sym]
    px = Decimal(str(px)).quantize(Decimal(1).scaleb(-m["price_decimals"]))
    code, _ = api(user, "POST", f"/users/{user_id[user]}/orders", {
        "idempotency_key": uuid7(), "market": sym,
        "base_account_id": account[user][m["base_asset"]["symbol"]],
        "quote_account_id": account[user][m["quote_asset"]["symbol"]],
        "side": side, "order_type": "limit", "time_in_force": "gtc",
        "base_quantity": str((Decimal(str(value)) / px).quantize(SIZE, ROUND_DOWN)),
        "quote_quantity": None, "limit_price": str(px),
        "trigger_price": None, "trigger_direction": None, "protection_price": None, "expire_time": None})
    return 200 <= code < 300


def trade(sym):
    """One market's turn: the price moves, someone offers at it and someone else takes it."""
    trend[sym] = 0.85 * trend[sym] + random.gauss(0, 0.0015)
    # the last term pulls a long run back towards where it started
    price[sym] *= 1 + trend[sym] + random.gauss(0, 0.0015) + 0.01 * (start[sym] / price[sym] - 1)
    px = price[sym]
    maker, taker = random.sample(BIG + ["rookie"] if random.random() < 0.2 else BIG, 2)
    value = random.uniform(8, 25) if "rookie" in (maker, taker) else random.uniform(30, 600)
    buys = trend[sym] >= 0 if random.random() < 0.7 else random.random() < 0.5
    results = [place(maker, sym, "sell" if buys else "buy", value, px),
               place(taker, sym, "buy" if buys else "sell", value, px)]
    if random.random() < 0.18:  # an order away from the price stays in the book
        away = random.choice([-1, 1]) * random.uniform(0.01, 0.05)
        results.append(place(random.choice(BIG), sym, "buy" if away < 0 else "sell",
                             random.uniform(50, 500), px * (1 + away)))
    return results


print(f"==> trading ({'until Ctrl-C' if LIVE else f'{ROUNDS} rounds'}); open {BASE}")
n = placed = refused = 0
try:
    with ThreadPoolExecutor(max_workers=8) as pool:
        while LIVE or n < ROUNDS:
            began = time.time()
            for results in pool.map(trade, markets):
                placed += sum(results)
                refused += len(results) - sum(results)
            n += 1
            if n % 10 == 0:
                print(f"    round {n}: {placed} orders placed, {refused} refused", flush=True)
            # spread over a few minutes, so the charts get more than one candle
            time.sleep(max(0.0, 5 - (time.time() - began)))
except KeyboardInterrupt:
    pass
print(f"==> done: {placed} orders placed, {refused} refused (a refused order is usually a player out of funds)")
PY
