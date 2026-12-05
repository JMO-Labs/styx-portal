# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

- **Owner/admin**: technical home-lab owner who self-hosts Styx, enrolls workstations, defines setups, proxies apps, and manages users, groups, SSO and settings. Often away from home with only a browser (work PC, phone).
- **Invited plain users**: family, friends or colleagues added by invite. They sign in and launch a desktop, workstation or app; they never configure anything. The UI must not overwhelm them with admin surface.

## Product Purpose

Styx Portal puts your machines and your apps in a browser tab. It launches containerized Linux desktops, streams physical workstations at low latency, and fronts home-lab apps behind one sign-in. Success: reach anything at home from anywhere, clientless, fast, with audio, clipboard, file transfer and SSO included, and without reverse-engineering the tool.

## Positioning

All three in one self-hosted, clientless portal behind one sign-in: disposable container desktops, real GPU workstations (private GNOME seat beside the physical login, AV1/HEVC/H.264 hardware encode), and proxied home-lab apps with SSO and group access. No paywall. Neighbors (Kasm, Guacamole, Parsec) each cover a slice.

## Operating Context

- Owner deploys via Docker Compose or k3s, behind Traefik and typically a Cloudflare Tunnel/Access.
- Workstations enroll with one command (`agent/enroll.sh`); agent runs Selkies behind an authenticated gateway.
- Proxied apps (Jellyfin, \*arr, Nextcloud, Home Assistant) open in a framed shell with a draggable dock (`frontend/src/shell/`, separate `shell.html` build).
- Used from desktop browsers and phones; work networks may block direct WebRTC (TURN needed).
- Docs at jmo-labs.github.io/styx-portal in three paths: Use, Operate, Build.

## Capabilities and Constraints

- Surfaces: login (password + matrix-card 2FA, OIDC/OAuth2 SSO), setup wizard, accept-invite, home ("Glance": Recent, Desktops, Apps, Containers), New container drawer (setups + LSIO catalog), connecting/desktop stream pages, admin settings (side nav: users, groups, SSO, settings, health/monitoring), app shell.
- Stack: React 19 + Vite + TypeScript, Tailwind, Radix, framer-motion, lucide icons; FastAPI backend. Build gate: `npm run build` (tsc -b).
- Light and dark themes both supported.
- Terminology: "desktops" (containers), "workstations" (enrolled physical machines), "apps"/"services" (proxied), "setups" (shared templates), "seat" (private GNOME session on a workstation).
- Agent: Linux only (Ubuntu 24.04 Wayland tested); no Windows/macOS agent.

## Brand Commitments

- Name: **Styx Portal** ("Styx" in the app header); Waves logo. Since 2026-12-05 the app follows the category standard at Linear/Vercel craft level: warm neutrals, hairline rules, one river-blue accent, Geist + Geist Mono. Teal/gold and decorative water effects are retired in the app (docs/brand assets may still carry them). The river survives only as language ("Connecting to…") and the Waves mark flowing while a connection is in progress.
- Voice: plain, candid, first-person in README; no hype ("Is it Fort Knox? Not even close").
- Credits Selkies Project prominently; that attribution stays.
- Assets: `docs/assets/brand/` (banner, header, hero, wide, social preview, brand.css/js).

## Evidence on Hand

- Real screenshots: `docs/assets/screens/` (dashboard, admin, services, login, 2FA, enroll, health, monitoring, light mode).
- Architecture diagrams: `docs/assets/diagrams/`.
- No testimonials, user counts, customers or benchmarks published; do not fabricate them. Latency harness exists (`e2e/stream-ab`) but no public numbers.

## Product Principles

1. Clientless first: everything works in a browser tab, no installs for users.
2. Plain users see only what they can launch; admin depth stays out of their way.
3. Speed is the feature: streaming latency and quick launch outrank decoration.
4. Nice things included: audio, clipboard, files, SSO are defaults, not upsells.
5. Honest about limits: say what isn't supported or secure rather than overclaim.

## Accessibility & Inclusion

WCAG 2.2 AA: contrast, full keyboard operation, visible focus, `prefers-reduced-motion` honored (animated login backgrounds, water/wave effects must calm or stop).
