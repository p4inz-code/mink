# UI and typography references

Saved 2026-12-03 from the owner. These are for ideas and craft, not for copying code or text. All of them are React
or tool sites; our site is plain HTML, CSS and a little JavaScript, so we borrow the idea and write our own.

| Reference | What it is | What we take | What we leave |
| --- | --- | --- | --- |
| Unlumen UI (ui.unlumen.com) | React components on shadcn, Tailwind and Motion; motion that responds to the pointer and page | Pointer-aware light on cards (already used), soft glow on the primary button, floating tooltips | Aurora blurs and glow everywhere: they read as generated |
| Magic UI (magicui.design) | Animated React components: marquee, text reveal, number ticker, border beam, blur fade | Number ticker for the benchmark figures, a slow marquee of the Windows calls MINK can reach, blur-fade as sections enter | Beams and sparkles |
| SmoothUI (smoothui.dev) | Motion-driven React components, MIT | Easing curves, spring-like hover, staged list reveals | Decorative loops |
| Retro UI (retroui.shadcn.io) | Neo-brutalist components: hard edges, offset shadows, thick borders | Hard-edged code windows, an offset shadow on the terminal, mono labels | Loud colours; we stay black, white and grey |
| Typeface Animator (typefaceanimator.com) | No-code text animation tool | Per-letter reveal on the hero line, once, honouring reduced motion | Looping text effects |
| Type Garden (type-garden.vercel.app, by Akshat Agarwal) | A black page where typing grows letters into a poster | Large confident type on black, tight tracking on display sizes, letter-by-letter motion | The toy interaction itself |

## Rules for using them on the MINK site

1. Black, white and grey only, with the liquid-metal and glass finish on surfaces, never on the logo.
2. One motion idea per section. Motion respects `prefers-reduced-motion` and the page works without JavaScript.
3. Type does the work: a display face for headings, a readable text face, a mono face for code, a fixed scale and
   one measure (line length) for prose.
4. No emoji, no gradient text, no glowing orbs, no stock icon rows, no filler phrases.
5. Every effect must be removable by deleting a few lines.

Checked by reading the sites on 2026-12-03: Type Garden and Typeface Animator were opened; the others were
read from their public descriptions, so confirm details on the sites before building.
