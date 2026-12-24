---
name: Styx Portal
description: Your machines and apps in a browser tab; a precise instrument, not a dashboard.
colors:
  primary: "#1F5F8B"
  primary-foreground: "#FFFFFF"
  background: "#FAFAF9"
  foreground: "#0C0C0B"
  card: "#FFFFFF"
  muted: "#F1F0EC"
  muted-foreground: "#6F6F6A"
  border: "#E7E6E1"
  input: "#8C8C85"
  destructive: "#B42318"
  success: "#16A34A"
  success-foreground: "#15803D"
  warning: "#D97706"
  warning-foreground: "#A15C07"
  screen: "#17191C"
  primary-dark: "#6AA3D3"
  primary-foreground-dark: "#0C0C0B"
  background-dark: "#0E0E0D"
  foreground-dark: "#ECECE7"
  card-dark: "#161615"
  muted-dark: "#1E1E1C"
  muted-foreground-dark: "#9A9A92"
  border-dark: "#262624"
  input-dark: "#6A6A63"
  destructive-dark: "#F08A7E"
  success-dark: "#22C55E"
  success-foreground-dark: "#4ADE80"
  warning-dark: "#F59E0B"
  warning-foreground-dark: "#FBBF24"
  screen-dark: "#050505"
typography:
  display:
    fontFamily: "Geist Variable, ui-sans-serif, system-ui, sans-serif"
    fontSize: "clamp(40px, 5.6vw, 76px)"
    fontWeight: 600
    lineHeight: 0.95
    letterSpacing: "-0.05em"
  headline:
    fontFamily: "Geist Variable, ui-sans-serif, system-ui, sans-serif"
    fontSize: "22px"
    fontWeight: 600
    lineHeight: "28px"
    letterSpacing: "-0.025em"
  title:
    fontFamily: "Geist Variable, ui-sans-serif, system-ui, sans-serif"
    fontSize: "17px"
    fontWeight: 600
    lineHeight: "28px"
    letterSpacing: "-0.025em"
  body:
    fontFamily: "Geist Variable, ui-sans-serif, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.5
    fontFeature: "tnum"
  label:
    fontFamily: "Geist Variable, ui-sans-serif, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.5
  readout:
    fontFamily: "Geist Mono Variable, ui-monospace, monospace"
    fontSize: "12.5px"
    fontWeight: 400
    letterSpacing: "-0.01em"
  readout-fact:
    fontFamily: "Geist Mono Variable, ui-monospace, monospace"
    fontSize: "16px"
    fontWeight: 500
    letterSpacing: "-0.02em"
rounded:
  sm: "4px"
  md: "6px"
  lg: "8px"
  app: "10px"
  xl: "12px"
  full: "9999px"
spacing:
  unit: "4px"
  row: "52px"
  gutter: "48px"
  section-y: "44px"
  section-label: "200px"
  page-max: "1120px"
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.primary-foreground}"
    rounded: "{rounded.md}"
    height: "36px"
    padding: "8px 16px"
  button-primary-dark:
    backgroundColor: "{colors.primary-dark}"
    textColor: "{colors.primary-foreground-dark}"
  button-hero:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.primary-foreground}"
    rounded: "{rounded.md}"
    height: "44px"
    padding: "0 20px"
  button-outline:
    backgroundColor: "{colors.background}"
    textColor: "{colors.foreground}"
    rounded: "{rounded.md}"
    height: "32px"
    padding: "0 12px"
  button-ink:
    backgroundColor: "{colors.foreground}"
    textColor: "{colors.background}"
    rounded: "{rounded.md}"
    height: "32px"
    padding: "0 12px"
  input:
    backgroundColor: "{colors.background}"
    textColor: "{colors.foreground}"
    rounded: "{rounded.md}"
    height: "36px"
    padding: "4px 12px"
  list-row:
    textColor: "{colors.foreground}"
    height: "{spacing.row}"
  status-dot:
    size: "7px"
    rounded: "{rounded.full}"
  live-screen:
    backgroundColor: "{colors.screen}"
    rounded: "{rounded.xl}"
  panel:
    backgroundColor: "{colors.card}"
    rounded: "{rounded.lg}"
---

# Design System: Styx Portal

## Overview

**Creative North Star: "The Precise Instrument"**

Styx is one thing to return to and everything else a quiet ruled list. Home leads with what you last used, large and live, with a single accent action; desktops, apps and containers follow as hairline-ruled rows with the section name and count in a left column. Warm neutrals carry the page, one river-blue accent marks the one thing to do, and every measured value reads in mono like instrument output.

Density is calm, not sparse: 52px rows, generous section rhythm, no boxes around lists. Depth exists only where something is live (the thumbnail screen). The river survives as language and motion only: the Waves mark flows while a connection is in progress, and nowhere else.

Retired and not to return: teal/gold palette, glyph beams, glass buttons, gold rules, header hatch.

**The login sea (the one exception).** The sign-in page is the identity moment: a perspective sea of river-blue lines under a Bayer-dithered sky (soft sun top-left, slow dithered clouds), `frontend/src/lib/login-sea.ts`, colours `--sea-line/--sea-dot/--sea-sun`. Each line is a depth slice of one height field and the focal length follows the page height, so a wider page shows more sea, never a stretched one. Still under reduced motion. The centred sign-in card floats over it and carries overlay depth (`.login-card`). Nowhere else in the app.

**Key Characteristics:**
- Warm neutral ground, hairline rules, one blue accent.
- Geist for words, Geist Mono for measurements.
- Ruled lists, not card grids; flat panels in Admin.
- Status is a 7px dot plus a plain word.
- Motion 150-350ms ease-out; reduced motion stops it.

## Colors

Warm near-neutrals in both themes with a single river blue; status hues appear only as dots, meters and short status text.

### Primary
- **River Blue** (light `primary`, dark `primary-dark`): the single primary action per view, focus ring, text links, the Waves mark, the "connected" dot, usage meter fills. In dark mode the accent lifts to a pale river blue with ink text, because primary doubles as link text and the deep blue fails 4.5:1 on the dark ground.

### Neutral
- **Paper / Night** (`background`, `background-dark`): page ground.
- **Ink / Bone** (`foreground`, `foreground-dark`): text, and the fill of the ink button.
- **Card** (`card`, `card-dark`): flat Admin panels, the status rail, popovers.
- **Muted** (`muted`, `muted-dark`): skeletons, meter tracks, hover fills.
- **Stone** (`muted-foreground`, `muted-foreground-dark`): secondary text, notes, readouts.
- **Hairline** (`border`, `border-dark`): every rule and panel edge.
- **Field Edge** (`input`, `input-dark`): input and outline-button strokes (3:1 non-text).
- **Screen** (`screen`, `screen-dark`): the backing of a live thumbnail.

### Status
- **Success / Warning / Destructive**: dot and meter fills; the `-foreground` variants are the text-safe shades. Every colour is a CSS variable in `frontend/src/styles/globals.css` (the live screen backing is `.styx-screen` there); the text pairs are contrast-tested in `frontend/src/styles/tokens.ts`.

### Named Rules
**The One Voice Rule.** The accent appears on the single primary action of a view, the focus ring, links, the Waves mark, the "connected" dot and usage meter fills. Nothing else is blue. Secondary actions are outline; a connected desktop's in-row Resume is an ink button.

**The Tested Pair Rule.** A new text/background pair is added to `TEXT_PAIRS` and must pass 4.5:1 before it ships.

## Typography

**Body Font:** Geist (Geist Variable, ui-sans-serif fallback)
**Label/Mono Font:** Geist Mono (Geist Mono Variable, ui-monospace fallback)

**Character:** A neutral grotesk set tight at the top, with a mono that makes numbers feel measured rather than decorated. Root size is 15px; tabular numerals everywhere.

### Hierarchy
- **Display** (600, clamp 40-76px, 0.95): the lead item's name on Home only.
- **Headline** (600, 22px/28px, -0.025em): Home section names, Admin page titles, the Connecting label.
- **Title** (600, 17px/28px): section breaks inside Admin.
- **Body** (400, 15px, 1.5): rows, prose; notes at 13.5px in Stone.
- **Label** (400, 12px): fact labels under readouts, small help.
- **Readout** (Geist Mono 12.5px, Stone): uptime, idle, counts, GPU, "4 of 6 apps up". Facts strip uses 16px/500.

### Named Rules
**The Measured Value Rule.** Anything measured (time, count, spec, percentage) is set in the readout face; words never are.

## Layout

Home is a single 1120px column. Each section is a two-column grid: a 200px left column (name, mono count, note, optional outline action) and content on the right, separated by a 48px gutter, ruled above, 44px vertical padding (36px on mobile, where the left column stacks inline). The hero splits 1.7fr / 1fr: live screen left, name, three-cell readout strip, accent action and up to two compact recent rows right.

Lists are ruled rows of 52px minimum: name left, status (dot + word) at 150px, readout right-aligned, action and row menu last. A desktop's usage line sits under its name. Below 1024px a desktop's right-aligned readout is hidden; below 640px its status is too, and stays available to screen readers. Admin keeps its side-nav structure; the 320px status rail (56px collapsed) sits on the right for admins on desktop only.

## Elevation & Depth

Flat by default. Panels are card fill plus a hairline, no shadow. Depth is reserved for live screens and for floating overlays (menus, dialogs, tooltips) that must lift off the page.

### Shadow Vocabulary
- **Live screen, light** (`box-shadow: 0 1px 0 #0000000a, 0 24px 48px -24px #0C0C0B40`): the live thumbnail.
- **Live screen, dark** (`box-shadow: 0 0 0 1px #ffffff12, 0 24px 60px -20px #000`): same, in dark.

### Named Rules
**The Live-Only Depth Rule.** If it is not a live screen or a floating overlay, it is flat.

## Shapes

Gently rounded and consistent: 6px for buttons and fields, 8px for panels and app tiles' outer rows, 10px for app dock items, 12px for the live screen. Dots and meters are full pills; the idle meter is a 3px bar. Rules are 1px hairlines; the active Admin nav item is marked by a 2px ink underline, not color.

## Components

### Buttons
- **Primary:** River Blue fill, 36px tall (44px on touch), 6px radius, 500 weight; hover mixes toward ink. One per view.
- **Hero action:** the Home Resume/Connect, 44px, carries an `R` key hint (hidden on mobile).
- **Outline:** background fill, Field Edge stroke, hover to Muted. Default for secondary and in-row actions.
- **Ink:** foreground fill, background text; only for Resume on a desktop you are already connected to.
- **Focus:** 2px River Blue ring, always visible.

### Inputs / Fields
- **Style:** transparent fill, Field Edge stroke, 6px radius, 36px (44px touch).
- **Focus:** stroke and 2px ring in River Blue. **Error:** destructive stroke.

### Lists (signature)
Hairline-ruled rows, no container box. Status is `StatusBadge plain`: a 7px dot and a plain word. Readouts right-aligned in mono. Running containers show an idle meter (64x3px) that turns warning at 80% of the idle limit with "N min left".

### Usage Meters
What a workstation's processor, memory and graphics are doing, from its last heartbeat. A meter is a word label in Stone, the percentage in mono on the right, and a 6px pill bar below (River Blue on Muted) that eases to a new value in 300ms.
- **Admin workstation rows:** three meters in one row between the name and the actions. Below 900px they take their own line under the name; below 640px the actions go under them. One that is not reported shows an em dash, so columns stay aligned.
- **Home desktop row:** the same in one quiet readout line under the name, "CPU 23%  Mem 41%  GPU 87%". One that is not reported is left out, and an offline desktop has no line.
- **Desktop details sheet:** the three meters, only when something is reported.

### Apps
Icon dock items (44px icon, 10px radius) in an auto-fill grid; health is a small corner dot. An unreachable app gets a faint destructive wash, the word "Unreachable" and a "Check again" link; it stays clickable.

### Navigation
64px header with a bottom hairline: Waves mark in River Blue + "Styx", Home/Admin tabs (active = Muted fill, ink text), a mono apps-up readout, account menu, theme toggle.

### Connecting (signature)
Centered 300px column: the Waves mark flowing (`.styx-flow`, dashed strokes, 1.1s linear), the target name in Headline, and the real steps in mono: "Reserving a seat", then "Opening the stream" (done = check, now = pulsing accent dot, todo = hollow dot). The flow stops under reduced motion. Home's `R` key resumes the lead recent item unless focus is in a field or a dialog is open.

### Auth
Centered 360px column on the page ground, mark top-left, a mono footer readout bottom-left. No brand panel, no background effects.

## Do's and Don'ts

### Do:
- **Do** use the accent once per view; make every other action outline.
- **Do** set measured values in Geist Mono via the readout style.
- **Do** show status as a 7px dot plus a plain word.
- **Do** group with spacing and 1px hairlines before reaching for a panel.
- **Do** keep motion 150-350ms ease-out and stop it under `prefers-reduced-motion`.
- **Do** add new text colors to `TEXT_PAIRS` and keep them at 4.5:1.

### Don't:
- **Don't** add shadows to panels or cards; depth belongs to live screens and overlays.
- **Don't** animate the Waves mark anywhere but an in-progress connection.
- **Don't** bring back teal/gold, glyph beams, glass buttons, gold rules or the header hatch, or use the login sea outside the sign-in page.
- **Don't** use the deep river blue as text on the dark ground.
- **Don't** use uppercase tracked kicker labels above headings or fields.
