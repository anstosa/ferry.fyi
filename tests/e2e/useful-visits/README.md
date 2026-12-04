# Useful visits browser fixture

Run locally without live providers:

```sh
yarn vite build --config tests/e2e/useful-visits/vite.config.ts
node tests/e2e/useful-visits/browser-check.mjs
```

The browser check fulfills only manifest-bound fixture assets and exact configured Google scripts with inert responses. It blocks all collection requests (including fixture-ID collection), all other requests, and service workers. No request is forwarded. No real server is required: Playwright fulfills the loopback URL itself.

The check also uses native intersection observations to prove that an edge-only (zero-area) intersection re-arms after scrolling into positive visible area.

This proves production analytics and continuous-exposure hook behavior, plus a modeled fulfilled/rejected share boundary. It also verifies the initial-document AI referral boundary with real render/SSR providers: supported ChatGPT and Perplexity sources become one fixed provider event after normal analytics activation, while lookalike sources and noncanonical, noindex, dated, native, alternate-host, or missing snapshots remain silent. The raw referrer is absent from app-owned commands and browser storage.

Production action callsites are covered separately by component tests. The fixture uses inert provider scripts, so it proves Ferry FYI's app-owned command and request boundary; it does not prove GA ingestion, provider-side serialization, recipient delivery, or production GTM configuration.
