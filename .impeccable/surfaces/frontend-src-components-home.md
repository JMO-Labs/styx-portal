---
version: 1
slug: "frontend-src-components-home"
primary_target: "frontend/src/components/home"
related_targets: []
---

## Direction contract

THESIS: Styx as a precise instrument, not a dashboard: one thing to return to, everything else a quiet ruled list. Refuses the category default of sidebar + card grid + boxed tables.

OWN-WORLD: Warm neutrals (light #FAFAF9 / ink #0C0C0B; dark #0E0E0D / #ECECE7), hairline rules #E7E6E1 / #252523, one river-blue accent #1F5F8B used only for the primary action and the mark. Geist for words, Geist Mono for every measured value (uptime, idle, counts, specs). No cards, no shadows except the live thumbnail; spacing and rules group content. Status = 7px dot + word.

STORY: The visitor sees what they last used, live, and resumes it in one click or the R key; scans desktops, apps and containers as ruled lists with section name and count on the left; sees what is down and can check it again; sees how close a container is to its idle stop.

FIRST VIEWPORT: Slim header (mark, Home/Admin, mono apps-up readout, avatar). Hero row: live thumbnail ~60% left; right column mono eyebrow, machine name at 76px tight, a three-cell mono readout strip, accent Resume button with R hint, two compact recent rows below. Section rows start under the fold line.

FORM: Category standard (canon), Linear/Vercel craft bar, distilled + bolder + delight; seed:4e62b1ee1719c618. Signature interaction: Resume becomes the real connect steps ("Crossing to …"), the Waves mark flows only while connecting. Motion: 150-350ms ease-out, none under reduced motion.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
