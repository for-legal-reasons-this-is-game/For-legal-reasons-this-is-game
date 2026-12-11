# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Players competing against each other in a simulated trading game. They trade stocks and coins with play money and compare net worth. Built as a 42 curriculum project (ft_transcendence); also read by evaluators, but players are the primary users. Visitors can browse markets without logging in, and admins (the house) manage them.

## Product Purpose

"For Legal Reasons, this is Game" is a real-time simulated exchange. Our own matching engine runs one order book per market, prices move only because players trade, and a React web app shows markets, charts, order books, trades, wallets and the game layer. Success means players can trade quickly and see live results.

## Positioning

A trading simulator that is a game, not financial advice: real matching over fake money, with a deliberately playful voice.

## Operating Context

Workflows: view markets, place and cancel limit orders, follow trades, open and close wallets, claim daily rewards and quests, check the rich list. Admins add assets, open and halt markets, set daily rewards and fund players. Runs on Kubernetes (minikube) through `make`, with Infisical for secrets and Keycloak for login.

## Capabilities and Constraints

- Frontend: React 19, TypeScript, Vite, Tailwind CSS 4, TanStack Query, lightweight-charts.
- Fonts, self-hosted: Unbounded (display), Schibsted Grotesk (body), Martian Mono (numbers).
- Design tokens in `src/index.css`: two materials, paper and LED board. Shared components in `src/ui/`.
- Trades are pushed over a WebSocket; the order book and balances are polled.
- Only good-till-cancelled limit orders exist; no modify and no fees.

## Brand Commitments

The playful tone is part of the identity: keep the joking name "For Legal Reasons, this is Game" and its voice.

## Evidence on Hand

No real users, testimonials or benchmarks exist. Do not invent any.

## Product Principles

- It is a game: playful voice, never financial advice.
- Live data is the centerpiece; keep prices and order state fast to read.
- Speed and clarity of trading actions outrank decoration.

## Accessibility & Inclusion

No product-specific standard was set; use sensible defaults. Chrome, Firefox, Safari and Edge are supported.
