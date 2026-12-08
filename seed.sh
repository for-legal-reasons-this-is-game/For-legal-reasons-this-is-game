#!/usr/bin/env bash
# Seeds a running stack with the markets in seed/prices.json, all against EUR: each one open, with a
# last price and house orders around it. Everything goes through the public API (and Keycloak's
# admin API for the second house account), the same way the website does it.
#
#   make              runs it at the end
#   make seed         runs it again, which only does what is missing
#
# The house is e2e-admin plus "house", which exists so the opening trade has two sides.
# What was done is remembered in ~/.cache/transcendence-seed.json (`make clean` removes it).
set -euo pipefail
cd "$(dirname "$0")"

BASE="${BASE:-https://localhost:8443}"
KC="${KC:-https://keycloak.localhost:8443}"
CA="${CA:-$HOME/transcendence-notes/local-ca.crt}"
# the passwords of the accounts it logs in as
[ -f .env ] || { echo "seed: no .env. Is the stack up? (make)" >&2; exit 1; }
E2E_ADMIN_PASSWORD="$(sed -n 's/^E2E_ADMIN_PASSWORD=//p' .env)"
PLAYER_PASSWORD="$(sed -n 's/^PLAYER_PASSWORD=//p' .env)"
[ -n "$E2E_ADMIN_PASSWORD" ] && [ -n "$PLAYER_PASSWORD" ] || { echo "seed: .env has no passwords. Add them from .env.example" >&2; exit 1; }
HOUSE_USER="house"
HOUSE_PASSWORD="$PLAYER_PASSWORD"
ADMIN_USER="e2e-admin"
ADMIN_PASSWORD="$E2E_ADMIN_PASSWORD"

for tool in curl python3 kubectl; do
  command -v "$tool" >/dev/null || { echo "seed: $tool is needed" >&2; exit 1; }
done
[ -f "$CA" ] || { echo "seed: $CA not found. Is the stack up? (make)" >&2; exit 1; }

C=(curl -s --max-time 30 --cacert "$CA" --resolve "keycloak.localhost:8443:127.0.0.1")
redirect_of() { "${C[@]}" -o /dev/null -w '%{redirect_url}' "$@"; }

echo "==> waiting for the API and Keycloak"
for i in $(seq 1 150); do
  api_code="$("${C[@]}" -o /dev/null -w '%{http_code}' "$BASE/api/v1/markets" || true)"
  kc_code="$("${C[@]}" -o /dev/null -w '%{http_code}' "$KC/realms/e2e" || true)"
  [ "$api_code" = 200 ] && [ "$kc_code" = 200 ] && break
  [ "$i" = 150 ] && { echo "seed: the stack does not answer (API $api_code, Keycloak $kc_code)" >&2; exit 1; }
  sleep 2
done

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# --- the second house account in Keycloak --------------------------------------------------------
KC_ADMIN_PASSWORD="$(kubectl -n keycloak get secret keycloak-admin-credentials \
  -o jsonpath='{.data.KC_BOOTSTRAP_ADMIN_PASSWORD}' | base64 -d)"
TOKEN="$("${C[@]}" -d grant_type=password -d client_id=admin-cli -d username=admin \
  --data-urlencode "password=$KC_ADMIN_PASSWORD" "$KC/realms/master/protocol/openid-connect/token" |
  python3 -c 'import sys,json; print(json.load(sys.stdin)["access_token"])')"
kc() { "${C[@]}" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' "$@"; }

# 201 created, 409 already there: both fine
kc -o /dev/null -X POST "$KC/admin/realms/e2e/users" -d "{\"username\":\"$HOUSE_USER\",\"enabled\":true,\
\"emailVerified\":true,\"email\":\"$HOUSE_USER@example.com\",\"firstName\":\"The\",\"lastName\":\"House\",\
\"credentials\":[{\"type\":\"password\",\"value\":\"$HOUSE_PASSWORD\",\"temporary\":false}]}"
id="$(kc "$KC/admin/realms/e2e/users?username=$HOUSE_USER&exact=true" |
  python3 -c 'import sys,json; print(json.load(sys.stdin)[0]["id"])')"
# the `house` role keeps this account off the leaderboard
kc -o /dev/null -X POST "$KC/admin/realms/e2e/roles" -d '{"name":"house"}'
kc -o /dev/null -X POST "$KC/admin/realms/e2e/users/$id/role-mappings/realm" \
  -d "[$(kc "$KC/admin/realms/e2e/roles/user"),$(kc "$KC/admin/realms/e2e/roles/house")]"

# --- log in the way a browser does, keeping the session cookies in $WORK ---------------------------
login() { # login <user> <password>
  local u="$1" p="$2" bj="$WORK/jar-$1" kj="$WORK/kc-$1" auth_url page action cb
  auth_url="$(redirect_of -c "$bj" "$BASE/api/v1/auth/login")"
  page="$("${C[@]}" -c "$kj" -b "$kj" "$auth_url")"
  action="$(printf '%s' "$page" | grep -o 'action="[^"]*"' | head -1 | sed 's/^action="//; s/"$//; s/&amp;/\&/g')"
  [ -n "$action" ] || { echo "seed: Keycloak login form not found for $u" >&2; exit 1; }
  cb="$(redirect_of -c "$kj" -b "$kj" --data-urlencode "username=$u" --data-urlencode "password=$p" \
    --data-urlencode "credentialId=" "$action")"
  case "$cb" in *"/auth/callback"*) ;; *) echo "seed: login refused for $u" >&2; exit 1 ;; esac
  "${C[@]}" -o /dev/null -c "$bj" -b "$bj" "$cb"
}
login "$ADMIN_USER" "$ADMIN_PASSWORD"
login "$HOUSE_USER" "$HOUSE_PASSWORD"

# --- everything else is API calls ----------------------------------------------------------------
export BASE CA WORK ADMIN_USER HOUSE_USER
export STATE="${SEED_STATE:-$HOME/.cache/transcendence-seed.json}"
mkdir -p "$(dirname "$STATE")"

python3 - <<'PY'
import json, os, subprocess, sys, time, uuid
from decimal import Decimal, ROUND_DOWN, ROUND_UP

BASE, CA, WORK, STATE = (os.environ[k] for k in ("BASE", "CA", "WORK", "STATE"))
ADMIN, HOUSE = os.environ["ADMIN_USER"], os.environ["HOUSE_USER"]
ASSETS = json.load(open("seed/prices.json"))["assets"]
MARKETS = {f"{a['symbol']}-EUR": a for a in ASSETS}
SIZE = Decimal("0.0001")  # every order quantity has 4 decimals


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
        sys.exit(f"seed: {what} failed (HTTP {code}) {data if data else ''}")
    return data


def wait_for(check, seconds):
    deadline = time.time() + seconds
    while True:
        if check():
            return True
        if time.time() > deadline:
            return False
        time.sleep(2)


# --- assets and markets (only what is missing) ---------------------------------------------------
print("==> assets and markets")
have = {l["symbol"] for l in must(api(ADMIN, "GET", "/ledgers"), "listing assets")}
for a in ASSETS:
    if a["symbol"] not in have:
        body = {k: a[k] for k in ("symbol", "name", "decimals")}
        must(api(ADMIN, "POST", "/ledgers", body), f"creating {a['symbol']}")


# --- the daily reward, in EUR. A day an admin already set is left alone ---------------------------
print("==> daily rewards")
configured = {r["day"] for r in must(api(ADMIN, "GET", "/daily-rewards"), "listing daily rewards")}
for day, amount in enumerate((5, 10, 15, 20, 25, 35, 50), start=1):
    if day not in configured:
        must(api(ADMIN, "PUT", f"/daily-rewards/{day}", {"asset": "EUR", "amount": str(amount)}),
             f"setting the day {day} reward")

def markets():
    return {m["symbol"]: m for m in must(api(ADMIN, "GET", "/markets"), "listing markets")}


have = markets()
for sym, a in MARKETS.items():
    if sym not in have:
        must(api(ADMIN, "POST", "/markets", {
            "symbol": sym, "base_ledger_symbol": a["symbol"], "quote_ledger_symbol": "EUR",
            "price_decimals": len(a["price_eur"].partition(".")[2]), "min_base_quantity": "0.0001",
            "min_quote_quantity": "1", "quantity_step": None, "price_step": None,
            "maker_fee_bps": 10, "taker_fee_bps": 25}), f"creating {sym}")


listing = {}  # the last answer we got


def all_open():
    code, data = api(ADMIN, "GET", "/markets")
    if code == 200:  # anything else is a hiccup while waiting: ask again
        listing.update({m["symbol"]: m for m in data})
    return all(listing.get(s, {}).get("status") == "trading" for s in MARKETS)


wait_for(all_open, 180)
# the others are seeded anyway, and these are named at the end
CLOSED = [s for s in MARKETS if listing.get(s, {}).get("status") != "trading"]
PRICE_DECIMALS = {s: m["price_decimals"] for s, m in listing.items()}

# --- house accounts and money --------------------------------------------------------------------
print("==> house accounts")
EMPTY = {"accounts": {}, "started": [], "done": []}
try:
    state = json.load(open(STATE))
except (OSError, ValueError):
    state = json.loads(json.dumps(EMPTY))
# a state file left over from a cluster that no longer exists
known = [(u, i) for u, accounts in state["accounts"].items() for i in accounts.values()]
if known and api(known[0][0], "GET", f"/accounts/{known[0][1]}")[0] == 404:
    state = json.loads(json.dumps(EMPTY))


def save():
    with open(STATE + ".tmp", "w") as f:
        json.dump(state, f, indent=1)
    os.replace(STATE + ".tmp", STATE)


user_id = {u: must(api(u, "GET", "/auth/me"), f"reading {u}")["user_id"] for u in (ADMIN, HOUSE)}
for u in (ADMIN, HOUSE):
    accounts = state["accounts"].setdefault(u, {})
    for symbol in ["EUR"] + [a["symbol"] for a in ASSETS]:
        if symbol not in accounts:
            acc = must(api(u, "POST", f"/users/{user_id[u]}/accounts",
                           {"name": f"{u} {symbol}", "ledger_symbol": symbol}), f"opening {u}'s {symbol} account")
            accounts[symbol] = acc["account_id"]
            save()


def active(user, account):
    code, data = api(user, "GET", f"/accounts/{account}")
    return code == 200 and data["account_status"] == "active"


for u, accounts in state["accounts"].items():
    for symbol, account in accounts.items():
        if not wait_for(lambda: active(u, account), 60):
            sys.exit(f"seed: {u}'s {symbol} account never became active")


def deposit(user, symbol, amount):
    account = state["accounts"][user][symbol]
    # the key comes from the account, so running this again pays nothing more. A key TigerBeetle
    # has already refused answers 409 forever, so the next one is tried.
    n = 0
    for _ in range(15):
        key = str(uuid.uuid5(uuid.UUID(account), str(n)))
        code, data = api(ADMIN, "POST", f"/accounts/{account}/deposit",
                         {"idempotency_key": key, "amount": str(amount)})
        if code in (200, 201):
            return
        n += code == 409
        time.sleep(1.5)
    sys.exit(f"seed: funding {user}'s {symbol} failed (HTTP {code}) {data if data else ''}")


deposit(ADMIN, "EUR", 100000)
deposit(HOUSE, "EUR", 10000)
for a in ASSETS:
    deposit(ADMIN, a["symbol"], (5000 / Decimal(a["price_eur"])).quantize(SIZE, ROUND_DOWN))


# --- opening trades, then the house orders -------------------------------------------------------
def order_key(user, sym, level):
    """The same key on every run, unless the order it made was rejected: that key is spent."""
    account = uuid.UUID(state["accounts"][user][MARKETS[sym]["symbol"]])
    code, page = api(user, "GET", f"/users/{user_id[user]}/orders?market={sym}&limit=100")
    spent = {o["idempotency_key"] for o in page["items"] if o["submission"] == "rejected"} if code == 200 else set()
    key, n = str(uuid.uuid5(account, f"{sym}:{level}")), 0
    while key in spent:
        n += 1
        key = str(uuid.uuid5(account, f"{sym}:{level}:{n}"))
    return key


def place(user, sym, side, qty, price, level):
    """Places one limit order. The key makes a second run return the same order."""
    base = MARKETS[sym]["symbol"]
    accounts = state["accounts"][user]
    code, data = api(user, "POST", f"/users/{user_id[user]}/orders", {
        "idempotency_key": order_key(user, sym, level), "market": sym,
        "base_account_id": accounts[base], "quote_account_id": accounts["EUR"],
        "side": side, "order_type": "limit", "time_in_force": "gtc",
        "base_quantity": str(qty), "quote_quantity": None, "limit_price": str(price),
        "trigger_price": None, "trigger_direction": None, "protection_price": None, "expire_time": None})
    if not 200 <= code < 300:
        print(f"    {sym}: {side} order refused (HTTP {code}) {data if data else ''}")
        return False
    return True


def last_price(sym):
    code, t = api(ADMIN, "GET", f"/markets/{sym}/ticker")
    return t.get("last_price") if code == 200 and t else None


def tick(sym):
    return Decimal(1).scaleb(-PRICE_DECIMALS[sym])


print("==> opening trades")
todo = []
for sym, a in MARKETS.items():
    # a price we didn't start ourselves means the market is already in use: leave it alone
    if sym in CLOSED or sym in state["done"] or (sym not in state["started"] and last_price(sym)):
        continue
    if sym not in state["started"]:
        state["started"].append(sym)
        save()
    price = Decimal(a["price_eur"]).quantize(tick(sym))
    qty = (20 / price).quantize(SIZE, ROUND_DOWN)
    if place(HOUSE, sym, "buy", qty, price, "open") and place(ADMIN, sym, "sell", qty, price, "open"):
        todo.append(sym)

waiting = set(todo)


def all_priced():
    waiting.difference_update([s for s in waiting if last_price(s)])
    return not waiting


wait_for(all_priced, 180)

print("==> house orders")
for sym in todo:
    if sym in waiting:
        continue
    price = Decimal(MARKETS[sym]["price_eur"])
    ok = True
    for percent in ("0.5", "1", "2"):
        step = Decimal(percent) / 100
        for side, factor, rounding in (("buy", 1 - step, ROUND_DOWN), ("sell", 1 + step, ROUND_UP)):
            px = (price * factor).quantize(tick(sym), rounding)
            qty = (1000 / px).quantize(SIZE, ROUND_DOWN)
            ok = place(ADMIN, sym, side, qty, px, f"{side}{percent}") and ok
    if ok:
        state["done"].append(sym)
        save()
        print("   ", sym)

missing = [s for s in MARKETS if s not in state["done"] and (s in CLOSED or s in state["started"])]
if missing:
    sys.exit(f"seed: not finished: {', '.join(missing)}. Run `make seed` again.")
print(f"==> seeded; open {BASE}")
PY
