#!/usr/bin/env bash
# Fills a running stack with something to look at: four players, four markets, funded wallets and
# a stream of trades between them. Everything goes through the public API (and Keycloak's admin
# API for the players), the same way the website does it.
#
#   ./demo.sh            set up what is missing, then trade for 30 rounds (a couple of minutes)
#   ./demo.sh 100        the same, for 100 rounds
#   ./demo.sh --live     the same, then keep trading until you press Ctrl-C
#   make demo            same as ./demo.sh
#
# Needs the stack up (`make`), curl, python3 and kubectl. Safe to run again: assets, markets and
# players that exist are left alone, and funding only happens once per fresh stack. (`make clean`
# forgets the saved account ids in ~/.cache/transcendence-demo.json along with the databases.)
#
# Players (password for all of them: game-password):  whale  ace  maverick  rookie
# The house (admin):                                   e2e-admin / e2e-password
set -euo pipefail
cd "$(dirname "$0")"

BASE="${BASE:-https://localhost:8443}"
KC="${KC:-https://keycloak.localhost:8443}"
CA="${CA:-$HOME/transcendence-notes/local-ca.crt}"
PLAYERS="whale ace maverick rookie"
PLAYER_PASSWORD="game-password"
ADMIN_USER="e2e-admin"
ADMIN_PASSWORD="e2e-password"
ROUNDS=30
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

C=(curl -s --cacert "$CA" --resolve "keycloak.localhost:8443:127.0.0.1")
redirect_of() { "${C[@]}" -o /dev/null -w '%{redirect_url}' "$@"; }

if [ "$("${C[@]}" -o /dev/null -w '%{http_code}' "$BASE/api/v1/markets" || true)" != "200" ]; then
  echo "demo: $BASE/api/v1/markets does not answer. Is the stack up (make) and the port forwarded (make forward)?" >&2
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
export STATE="${DEMO_STATE:-$HOME/.cache/transcendence-demo.json}"
mkdir -p "$(dirname "$STATE")"

python3 - <<'PY'
import json, os, random, subprocess, sys, time, uuid

BASE, CA, WORK = os.environ["BASE"], os.environ["CA"], os.environ["WORK"]
ADMIN, PLAYERS = os.environ["ADMIN_USER"], os.environ["PLAYERS"].split()
ROUNDS, LIVE, STATE = int(os.environ["ROUNDS"]), os.environ["LIVE"] == "1", os.environ["STATE"]


def uuid7():
    b = bytearray(int(time.time() * 1000).to_bytes(6, "big") + os.urandom(10))
    b[6] = (b[6] & 0x0F) | 0x70
    b[8] = (b[8] & 0x3F) | 0x80
    return str(uuid.UUID(bytes=bytes(b)))


def api(user, method, path, body=None):
    # Origin is checked on every request that changes something.
    cmd = ["curl", "-s", "--cacert", CA, "-b", f"{WORK}/jar-{user}", "-w", "\n%{http_code}",
           "-X", method, "-H", f"Origin: {BASE}"]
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


# --- assets and markets (only what is missing) ---------------------------------------------------
print("==> assets")
have = {l["symbol"] for l in must(api(ADMIN, "GET", "/ledgers"), "listing assets")}
for symbol, name, decimals in [("USD", "US Dollar", 2), ("EUR", "Euro", 2), ("BTC", "Bitcoin", 8), ("ETH", "Ether", 8)]:
    if symbol not in have:
        must(api(ADMIN, "POST", "/ledgers", {"symbol": symbol, "name": name, "decimals": decimals}), f"creating {symbol}")
        print("    created", symbol)

# symbol, base, quote, price decimals, min size, min value, start price, size range
MARKETS = {
    "BTC-USD": ("BTC", "USD", 2, "0.0001", "1", 64000.0, (0.01, 0.4)),
    "ETH-USD": ("ETH", "USD", 2, "0.001", "1", 3400.0, (0.1, 6)),
    "BTC-EUR": ("BTC", "EUR", 2, "0.0001", "1", 59000.0, (0.01, 0.3)),
    "ETH-BTC": ("ETH", "BTC", 6, "0.001", "0.0001", 0.053, (0.1, 5)),
}
print("==> markets")
have = {m["symbol"] for m in must(api(ADMIN, "GET", "/markets"), "listing markets")}
for sym, (base, quote, pd, min_base, min_quote, _, _) in MARKETS.items():
    if sym in have:
        continue
    body = {"symbol": sym, "base_ledger_symbol": base, "quote_ledger_symbol": quote, "price_decimals": pd,
            "min_base_quantity": min_base, "min_quote_quantity": min_quote, "quantity_step": None,
            "price_step": None, "maker_fee_bps": 10, "taker_fee_bps": 25}
    for _ in range(20):  # a new asset's fee account is made in the background; give it a moment
        code, data = api(ADMIN, "POST", "/markets", body)
        if code in (200, 201):
            break
        time.sleep(2)
    else:
        sys.exit(f"demo: creating {sym} failed (HTTP {code}) {data if data else ''}")
    print("    created", sym)

for _ in range(45):  # a new market starts halted until the trading engine confirms it
    status = {m["symbol"]: m["status"] for m in must(api(ADMIN, "GET", "/markets"), "listing markets")}
    if all(status.get(s) == "trading" for s in MARKETS):
        break
    time.sleep(2)
else:
    print("    (some markets are not trading yet; orders on them may be refused)")

# --- accounts and funding (once per fresh stack) -------------------------------------------------
FUNDS = {
    "whale":    {"USD": "5000000", "EUR": "1000000", "BTC": "200", "ETH": "3000"},
    "ace":      {"USD": "1500000", "EUR": "750000",  "BTC": "30",  "ETH": "600"},
    "maverick": {"USD": "1000000", "EUR": "500000",  "BTC": "20",  "ETH": "400"},
    "rookie":   {"USD": "5000",    "EUR": "1000",    "BTC": "0.1", "ETH": "2"},
}
print("==> wallets")
state = {}
try:
    state = json.load(open(STATE))
except (OSError, ValueError):
    pass


def still_valid(st):
    for u in PLAYERS:
        entry = st.get(u)
        if not entry:
            return False
        aid = next(iter(entry["accounts"].values()), None)
        if aid is None or api(u, "GET", f"/accounts/{aid}")[0] != 200:
            return False
    return True


if not still_valid(state):
    state = {}
    for u in PLAYERS:
        me = must(api(u, "GET", "/auth/me"), f"reading {u}")
        state[u] = {"id": me["user_id"], "accounts": {}}
        for sym in FUNDS[u]:
            acc = must(api(u, "POST", f"/users/{me['user_id']}/accounts", {"name": f"{u} {sym}", "ledger_symbol": sym}),
                       f"opening {u}'s {sym} account (if this player already has accounts from a "
                       f"previous run on this stack, run `make reset` for a clean start)")
            state[u]["accounts"][sym] = acc["account_id"]
    time.sleep(3)
    for u in PLAYERS:
        for sym, amount in FUNDS[u].items():
            for _ in range(10):  # an account takes a moment to become active
                code, data = api(ADMIN, "POST", f"/accounts/{state[u]['accounts'][sym]}/deposit",
                                 {"idempotency_key": uuid7(), "amount": amount})
                if code in (200, 201):
                    break
                time.sleep(1.5)
            else:
                sys.exit(f"demo: funding {u}'s {sym} failed (HTTP {code}) {data if data else ''}")
        print("    funded", u)
    json.dump(state, open(STATE, "w"), indent=1)
else:
    print("    already funded")

# --- trades --------------------------------------------------------------------------------------
big = ["whale", "ace", "maverick"]
price = {}
for sym, spec in MARKETS.items():
    code, t = api(ADMIN, "GET", f"/markets/{sym}/ticker")
    price[sym] = float(t["last_price"]) if code == 200 and t and t.get("last_price") else spec[5]
trend = {s: 0.0 for s in MARKETS}
placed = refused = 0


def place(user, sym, side, qty, px):
    global placed, refused
    base, quote, pd = MARKETS[sym][0], MARKETS[sym][1], MARKETS[sym][2]
    code, _ = api(user, "POST", f"/users/{state[user]['id']}/orders", {
        "idempotency_key": uuid7(), "market": sym,
        "base_account_id": state[user]["accounts"][base], "quote_account_id": state[user]["accounts"][quote],
        "side": side, "order_type": "limit", "time_in_force": "gtc",
        "base_quantity": f"{qty:.4f}", "quote_quantity": None, "limit_price": f"{px:.{pd}f}",
        "trigger_price": None, "trigger_direction": None, "protection_price": None, "expire_time": None})
    if 200 <= code < 300:
        placed += 1
    else:
        refused += 1


def one_round():
    for sym, spec in MARKETS.items():
        trend[sym] = 0.85 * trend[sym] + random.gauss(0, 0.0012)
        price[sym] *= 1 + trend[sym] + random.gauss(0, 0.0008)
        px = price[sym]
        pool = big + ["rookie"] if random.random() < 0.2 else big
        maker, taker = random.sample(pool, 2)
        qty = random.uniform(*spec[6]) * (0.05 if "rookie" in (maker, taker) else 1)
        buys = trend[sym] >= 0 if random.random() < 0.7 else random.random() < 0.5
        place(maker, sym, "sell" if buys else "buy", qty, px)  # rests in the book...
        place(taker, sym, "buy" if buys else "sell", qty, px)  # ...and this one takes it
        if random.random() < 0.18:  # an order away from the price stays in the book
            away = random.choice([-1, 1]) * random.uniform(0.02, 0.07)
            place(random.choice(big), sym, "buy" if away < 0 else "sell", random.uniform(*spec[6]) * 0.5, px * (1 + away))


print(f"==> trading ({'until Ctrl-C' if LIVE else f'{ROUNDS} rounds'}); open {BASE}")
n = 0
try:
    while LIVE or n < ROUNDS:
        one_round()
        n += 1
        if n % 10 == 0:
            print(f"    round {n}: {placed} orders placed, {refused} refused")
        time.sleep(1.5)
except KeyboardInterrupt:
    pass
print(f"==> done: {placed} orders placed, {refused} refused (a refused order is usually a player out of funds)")
PY
