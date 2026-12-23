# Brand — Passmanager

_Status: deferred_

The user chose to defer brand setup. The current visual design for the desktop app and website is documented in [UI design](docs/ui-design.md). The two builds share the mark, artwork and fonts in `design/`. The `frontend-design-guidelines` skill will quietly use defaults and will not prompt again.

To set up a real brand palette, typography, and voice at any time, run:

    /brand-design

or say: "pick brand colors"

When `brand-design` runs, it will detect this deferred state, skip the "confirm overwrite" step, and proceed directly to the full brand setup. The resulting palette will be applied to `app/globals.css` and this file will be replaced with the real brand documentation.

_Deferred at: 2026-12-04T00:56:00+03:00_
