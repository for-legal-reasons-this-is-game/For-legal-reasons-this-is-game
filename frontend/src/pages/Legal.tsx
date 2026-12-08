// Privacy Policy and Terms of Service. Public: readable without logging in.
// The privacy text describes what the app really stores. If that changes, change it here too.
import { useEffect, type ReactNode } from "react";
import { Panel } from "../ui/Panel";
import "./Legal.css";

const UPDATED = "8 December 2026";

function Document({ title, children }: { title: string; children: ReactNode }) {
    // the links are in the footer, so the page would otherwise open scrolled to the bottom
    // braces matter: newer browsers return a promise from scrollTo, which React would call as a cleanup
    useEffect(() => {
        window.scrollTo(0, 0);
    }, [title]);
    return (
        <article className="legal">
            <h1 className="sec-title">{title}</h1>
            <Panel>
                <p className="fine">Last updated: {UPDATED}</p>
                {children}
            </Panel>
        </article>
    );
}

export function Privacy() {
    return (
        <Document title="Privacy Policy">
            <p>
                This policy explains what personal information For Legal Reasons, this is Game (the “Service”) collects, why it is
                collected, how it is used and what choices you have. The Service is a trading simulation built as a student project. It
                does not handle real money.
            </p>

            <h2>1. Who is responsible</h2>
            <p>
                The people who run this installation of the Service (the “Operator”) are responsible for the personal information it
                holds. Questions and requests about your information should be sent to the Operator’s administrator.
            </p>

            <h2>2. Information we collect</h2>
            <p>
                <strong>Registration details.</strong> When you create an account you provide a username, a password, an email address
                and your first and last name. These are held by our login system (Keycloak). Your password is stored only as a salted
                hash and cannot be read by us.
            </p>
            <p>
                <strong>Game activity.</strong> We store your username, an internal account identifier, the date your account was
                created, your simulated wallets and balances, the orders you place, the trades you make, and the daily rewards and
                quests you complete.
            </p>
            <p>
                <strong>Technical information.</strong> Like most websites, our servers may record your IP address, browser type and
                the time of each request in their logs, and error details when something fails.
            </p>

            <h2>3. How we use your information</h2>
            <ul>
                <li>to create your account and log you in;</li>
                <li>to run the game: matching orders, keeping balances and paying rewards;</li>
                <li>to show the leaderboard;</li>
                <li>to keep the Service secure, investigate abuse and fix faults.</li>
            </ul>
            <p>
                We process this information because it is necessary to provide the Service you signed up for, and because we have a
                legitimate interest in keeping it secure and working.
            </p>

            <h2>4. What other people can see</h2>
            <p>
                Other signed-in players can see your username and the total value of your simulated holdings on the leaderboard.
                Prices, quantities and times of trades are public. Administrators can see player accounts, balances and orders in
                order to run the Service. Your password, email address and real name are never shown to other players.
            </p>

            <h2>5. Cookies and browser storage</h2>
            <p>
                We use only cookies that are strictly necessary: a session cookie that keeps you logged in, which expires after at
                most eight hours, and the cookies our login system needs to sign you in. Your browser also keeps a short note in
                session storage so that the same notification is not shown twice. We do not use advertising or analytics cookies.
            </p>

            <h2>6. Sharing</h2>
            <p>
                We do not sell your information, and we do not share it with advertisers or analytics providers. We disclose it only if
                the law requires us to, or where necessary to protect the Service and its users.
            </p>

            <h2>7. Retention</h2>
            <p>
                We keep your information for as long as your account exists or the installation is running. Server logs are kept only
                as long as needed for security and troubleshooting. When an installation is reset or shut down, its data is deleted.
            </p>

            <h2>8. Security</h2>
            <p>
                Connections to the Service are encrypted, passwords are hashed and access to administrative functions is restricted. No
                system is perfectly secure, so please use a password you do not use anywhere else.
            </p>

            <h2>9. Your rights</h2>
            <p>
                Depending on where you live, including under the General Data Protection Regulation (GDPR), you may have the right to
                access, correct, delete, restrict or receive a copy of your personal information, and to object to its processing. To
                use any of these rights, contact the Operator’s administrator. You also have the right to complain to your data
                protection authority.
            </p>

            <h2>10. Children</h2>
            <p>The Service is not directed at children under 16, and they should not create an account.</p>

            <h2>11. Changes to this policy</h2>
            <p>
                We may update this policy. The date above shows when it last changed. Significant changes will be announced on the
                Service.
            </p>
        </Document>
    );
}

export function Terms() {
    return (
        <Document title="Terms of Service">
            <p>
                These terms govern your use of For Legal Reasons, this is Game (the “Service”). By creating an account or using the
                Service you agree to them. If you do not agree, please do not use the Service.
            </p>

            <h2>1. The Service</h2>
            <p>
                The Service is a trading simulation built as a student project, for entertainment and education. All currencies,
                shares, crypto assets, balances, prices, trades and rewards are simulated. They have no monetary value, cannot be
                bought, sold or exchanged for anything of value, and cannot be withdrawn. Nothing on the Service is financial advice or
                an offer to trade any real asset. Company and asset names are used only to label simulated markets; the Service is not
                affiliated with or endorsed by their owners.
            </p>

            <h2>2. Eligibility and accounts</h2>
            <p>
                You must be at least 16 years old. Provide accurate registration details, keep your password confidential and tell the
                Operator’s administrator if you think someone else has used your account. You are responsible for what happens under
                your account.
            </p>

            <h2>3. Acceptable use</h2>
            <p>You agree not to:</p>
            <ul>
                <li>break any law or infringe anyone’s rights while using the Service;</li>
                <li>choose a username that is offensive, misleading or impersonates someone else;</li>
                <li>access accounts, data or systems you are not authorised to access;</li>
                <li>disrupt or overload the Service, or probe it for weaknesses without permission;</li>
                <li>exploit bugs to gain an advantage instead of reporting them.</li>
            </ul>

            <h2>4. Game rules and administration</h2>
            <p>
                To keep the game fair and working, the Operator may change markets, rewards and rules, halt trading, cancel orders,
                adjust balances or reset the game at any time. Your progress is not guaranteed to be kept.
            </p>

            <h2>5. Suspension and termination</h2>
            <p>
                The Operator may suspend or close an account that breaks these terms or puts the Service at risk. You may stop using the
                Service at any time and ask for your account to be deleted.
            </p>

            <h2>6. Availability and disclaimer</h2>
            <p>
                The Service is provided “as is” and “as available”, without warranties of any kind. We do not promise that it will be
                uninterrupted, free of errors or that data will never be lost.
            </p>

            <h2>7. Limitation of liability</h2>
            <p>
                To the fullest extent permitted by law, the Operator is not liable for any indirect or consequential loss, or for loss
                of data or of simulated balances, arising from your use of the Service. Nothing in these terms limits liability that
                cannot be limited by law.
            </p>

            <h2>8. Changes to these terms</h2>
            <p>
                We may update these terms. The date above shows when they last changed. Using the Service after a change means you
                accept the new terms.
            </p>

            <h2>9. Privacy</h2>
            <p>
                Our <a href="#/privacy">Privacy Policy</a> explains how we handle your personal information.
            </p>
        </Document>
    );
}
