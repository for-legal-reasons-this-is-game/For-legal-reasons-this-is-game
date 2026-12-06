# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Players competing against each other in a simulated trading game. They place paper trades on stocks, coins and options with fake money and compare results. Built as a 42 curriculum project (ft_transcendence); the project is also read by evaluators and API clients, but players are the primary users.

## Product Purpose

"For legal reasons this is game" is an API-first, real-time simulated trading platform. A trading engine matches orders and recalculates prices from platform activity, and a React web frontend shows markets, order books, trades, accounts and positions. Success means players can trade quickly and see live results.

## Positioning

A trading simulator that is a game, not financial advice: real-time matching and a public API over fake money, with a deliberately playful voice.

## Operating Context

Trading workflows: view markets and tickers, place and cancel orders, review trades, accounts, positions, deposits and transfers. Runs locally through `make` (Docker Compose, Infisical for secrets). Login is handled through Keycloak.

## Capabilities and Constraints

- Frontend: React 19, Vite, TanStack Query, lightweight-charts; fonts Hanken Grotesk and Bungee.
- Live prices and order events; public API usable from any language.
- Options and an admin / market-resolution flow are ideas, not implemented.

## Brand Commitments

The playful tone is part of the identity: keep the joking name "For legal reasons this is game" and its voice.

## Evidence on Hand

No real users, testimonials or benchmarks exist. Do not invent any.

## Product Principles

- It is a game: playful voice, never financial advice.
- Live data is the centerpiece; keep prices and order state fast to read.
- Speed and clarity of trading actions outrank decoration.
- The API-first design means the UI is one client among many.

## Accessibility & Inclusion

No product-specific standard was set; use sensible defaults.
