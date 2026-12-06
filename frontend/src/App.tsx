import { useState } from "react";

import { LoginGate } from "./auth/LoginGate";
import type { Me } from "./types/Me";
import { ListUsers } from "./user/ListUsers";
import { ListUserOrders } from "./user/ListUserOrders";

import { CreateAccount } from "./account/CreateAccount";
import { AccountLookup } from "./account/AccountLookup";

import { CreateLedger } from "./ledger/CreateLedger";
import { ListLedgers } from "./ledger/ListLedgers";
import { LedgerLookup } from "./ledger/LedgerLookup";

import { MarketLookup } from "./market/MarketLookup";
import { ListMarkets } from "./market/ListMarkets";

import { OrderLookup } from "./order/OrderLookup";

// Everything that needs a logged-in user. `me` is who they are: their id is used for their own
// orders and accounts, and their role decides which admin buttons show.
function Panel({ me }: { me: Me }) {
    const isAdmin = me.role === "admin";
    const [users, setUsers] = useState(false);
    const [createAccount, setCreateAccount] = useState(false);
    const [createLedger, setCreateLedger] = useState(false);
    const [ledgers, setLedgers] = useState(false);
    const [account, setAccount] = useState(false);
    const [ledger, setLedger] = useState(false);
    const [marketLookup, setMarketLookup] = useState(false);
    const [listMarkets, setListMarkets] = useState(false);
    const [userOrders, setUserOrders] = useState(false);
    const [orderLookup, setOrderLookup] = useState(false);

    return (
        <div>
            {isAdmin && (
                <>
                    <button
                        style={{ background: users ? "green" : "grey" }}
                        onClick={() => setUsers(!users)}>
                        List Users
                    </button>
                    <br />
                </>
            )}
            <button
                style={{ background: userOrders ? "green" : "grey" }}
                onClick={() => setUserOrders(!userOrders)}>
                User Orders
            </button>
            <br />
            <br />
            <button
                style={{ background: createAccount ? "green" : "grey" }}
                onClick={() => setCreateAccount(!createAccount)}>
                Create Account
            </button>
            <br />
            <button
                style={{ background: account ? "green" : "grey" }}
                onClick={() => setAccount(!account)}>
                Fetch Account
            </button>
            <br />
            <br />
            {isAdmin && (
                <>
                    <button
                        style={{ background: createLedger ? "green" : "grey" }}
                        onClick={() => setCreateLedger(!createLedger)}>
                        Create Ledger
                    </button>
                    <br />
                </>
            )}
            <button
                style={{ background: ledgers ? "green" : "grey" }}
                onClick={() => setLedgers(!ledgers)}>
                List Ledgers
            </button>
            <br />
            <button
                style={{ background: ledger ? "green" : "grey" }}
                onClick={() => setLedger(!ledger)}>
                Get Ledger
            </button>
            <br />
            <br />
            <button
                style={{ background: marketLookup ? "green" : "grey" }}
                onClick={() => setMarketLookup(!marketLookup)}>
                Market Lookup
            </button>
            <br />
            <button
                style={{ background: listMarkets ? "green" : "grey" }}
                onClick={() => setListMarkets(!listMarkets)}>
                List Markets
            </button>
            <br />
            <br />
            <button
                style={{ background: orderLookup ? "green" : "grey" }}
                onClick={() => setOrderLookup(!orderLookup)}>
                Order Lookup
            </button>
            <br />
            {isAdmin && users && <ListUsers />}
            {userOrders && <ListUserOrders userID={me.user_id} />}
            {createAccount && <CreateAccount userID={me.user_id} />}
            {account && <AccountLookup />}
            {isAdmin && createLedger && <CreateLedger />}
            {ledgers && <ListLedgers />}
            {ledger && <LedgerLookup />}
            {marketLookup && <MarketLookup />}
            {listMarkets && <ListMarkets />}
            {orderLookup && <OrderLookup />}
        </div>
    );
}

// The whole app: the login screen until someone is logged in, then the panel.
function App() {
    return <LoginGate>{(me) => <Panel me={me} />}</LoginGate>;
}

export default App;
