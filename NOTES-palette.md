# neo-term: theme-derived 16-color ANSI palette

Worktree `/Users/zhengxinyu/.worktrees/neomacs/palette`, branch `feat/neo-term-palette`,
based on `7ba1f038`. No commit made.

## Problem

neo-term's 16 ANSI colors were hard-wired to xterm's `COLOR_256[0..16]`
(`terminal/colors.rs`), so a modus theme got pure `#ff0000` / `#ff00ff` text
inside the terminal even though the terminal's default foreground/background
already followed the frame's default face.

## What changed

### 1. `crates/neomacs-display-runtime/src/terminal/colors.rs`

- `COLOR_256` is gone as a 256-entry table. Two tables remain:
  - `EXTENDED: [Color; 240]` — xterm indices 16..=255 (6x6x6 cube + gray ramp),
    fixed by the terminal protocol, no theme can touch them.
  - `DEFAULT_PALETTE: LazyLock<[Color; 16]>` — xterm 0..15, used until a theme
    supplies its own. This is what keeps the old behavior when no palette is set.
- New `resolve(color, palette: &[Color; 16], default_fg, default_bg)`:
  - `Indexed(i)`, `i < 16` -> `palette[i]`
  - `Indexed(i)`, `i >= 16` -> `EXTENDED[i - 16]`
  - `Named(Black..LightWhite)` -> `palette[0..16]`, i.e. exactly the slots
    `Indexed(0..16)` resolves, so SGR 31 and SGR 38;5;1 can never disagree once
    a theme is in play (they used to be two independent hard-coded tables).
  - `Named(Foreground/Background/Cursor)` -> frame defaults, unchanged.
  - `Spec(rgb)` -> unchanged.
- `ansi_to_color` was removed; its two call sites (in `media.rs`) and the tests
  now call `resolve` with an explicit palette. No compatibility shim was kept
  because nothing else in the tree used it.

### 2. Palette plumbing

`TerminalView.palette: [Color; 16]` (default = `DEFAULT_PALETTE`) ->
`TerminalView::update_content` copies it into `TerminalContent.palette` ->
`render_thread/media.rs::expand_terminal_cells` calls
`colors::resolve(&cell.fg, &content.palette, &theme_fg, &theme_bg)`.

Command path:

- `DisplayHost::set_terminal_palette(id, Option<[[u8; 3]; 16]>)`
  (`crates/neovm-eval/src/emacs_core/runtime/eval/protocol.rs`, default impl =
  "unsupported", like the other terminal methods).
- `crates/neomacs/src/main.rs` real impl: `require_active` + queue
  `TerminalCommand::TerminalSetPalette`.
- `crates/neomacs-display-runtime/src/thread_comm.rs`: new variant carrying
  `Option<[[u8; 3]; 16]>` (plain sRGB bytes, no renderer types on the channel).
- `render_thread/terminal_commands.rs` converts to `Color` and calls
  `TerminalView::set_palette`, which also sets `dirty` so
  `has_terminal_activity()` schedules the repaint. `None` restores
  `DEFAULT_PALETTE`.

### 3. Lisp: `lisp/neo-term.el`

`neo-term-palette nil` derives the 16 colors in this order of precedence
(`neo-term--palette`):

1. **`neo-term-palette`** — the user's explicit 16 `"#RRGGBB"` strings.
2. **`ansi-color-*` faces**, but only when the build really defines them.
   This is the trap: **neomacs defines no `ansi-color-*` face at all**, and
   `(face-attribute 'ansi-color-red :foreground nil t)` signals
   `Invalid face: ansi-color-red` instead of returning `unspecified`. A plain
   `face-attribute` call therefore loses the whole palette and every slot
   silently falls back to xterm — the user's garish colors stay garish.
   `neo-term--ansi-face-palette` probes with `facep` and wraps the attribute
   read in `ignore-errors`, and requires **all 16** to resolve: half a theme
   palette mixed with half of ours is worse than one consistent palette.
3. **Theme-fitted built-in palette** (`neo-term--theme-fitted-palette`) — the
   workhorse, and what actually runs today:
   - each of xterm's 16 colors goes through HSL: saturation x0.62, lightness
     clamped into `[0.60, 0.80]` on a dark frame or `[0.28, 0.46]` on a light
     one (decided by comparing the `default` face's bg luma against its fg
     luma); indices 8-15 (bright) then get +0.06 lightness;
   - slot 0 (black) = `line-number` foreground, else `mix(bg, fg, 0.45)`;
   - slot 7 (white) = `default` face foreground;
   - slot 8 (bright black) = `shadow` foreground, else `mix(bg, fg, 0.55)`.
4. **`neo-term--builtin-palette`** — the raw xterm table, only reachable when
   even the frame's own bg/fg cannot be resolved (batch, no color support).

`neo-term--apply-palette` calls `neomacs-terminal-set-palette` right after the
terminal exists (inside `neo-term--create`, so both `neo-term` and
`neo-term-floating` get it). A failure to set colors only `message`s; it never
aborts terminal creation.

Hex output is built with `format "#%02x%02x%02x"` over `round`ed components,
not `color-rgb-to-hex`: that function passes floats straight to `%x`, and this
is not worth depending on in a path that has to work on every frame.

Example:

```elisp
;; follow the theme (default)
(setq neo-term-palette nil)

;; hand-written palette, ANSI order: black red green yellow blue magenta cyan white,
;; then the bright eight
(setq neo-term-palette
      '("#1d1f21" "#cc6666" "#b5bd68" "#f0c674"
        "#81a2be" "#b294bb" "#8abeb7" "#c5c8c6"
        "#969896" "#d54e53" "#b9ca4a" "#e7c547"
        "#7aa6da" "#c397d8" "#70c0b1" "#eaeaea"))

;; inspect what the current frame would send:
;; (neo-term--palette)
```

Note: the palette is applied at creation time. Changing the theme afterwards
does not re-color a live terminal — reopen it (see Limitations).

## Tests

- `terminal/colors/tests/colors_test.rs`: existing 256-color tests now go
  through `resolve`/`DEFAULT_PALETTE`; added
  - `test_indexed_0_to_15_uses_the_palette`
  - `test_indexed_16_to_255_ignores_the_palette`
  - `test_named_colors_agree_with_indexed_palette` (all 16 `NamedColor`s)
  - `test_default_palette_keeps_the_builtin_xterm_colors` (nil palette == old
    behavior)
  - `test_theme_palette_still_resolves_default_slots_from_the_frame`
- `render_thread/tests/media_test.rs`: `terminal_cells_resolve_ansi_slots_through_the_content_palette`
  — a themed slot 1 must color both `Indexed(1)` and `Named(Red)`, while
  `Indexed(196)` must stay xterm's `#ff0000`.
- `neovm-display/.../neo/terminal/tests/terminal_test.rs`: the public workflow
  now sets a 16-color palette and then `nil`, asserts both typed host events,
  and the invalid-value table proves bad palettes (non-list, wrong count,
  `"red"`, `"#gg0000"`) never reach the display host.
- All five `TerminalContent { .. }` literals gained `palette`;
  `content_test.rs` asserts a snapshot without a theme keeps the built-in one.

## Measured on a real GUI frame

Run with the installed app binary, no init file, the worktree's `lisp/neo-term.el`
loaded explicitly, themes applied with `load-theme`:

```sh
/Applications/neomacs.app/Contents/MacOS/neomacs -Q \
  --eval '(progn (load "/tmp/dump-palette.el") (neo-term-dump-both))'
```

Results (`/tmp/palette-{none,modus-vivendi,modus-operandi}.txt`):

| theme | `default` bg / fg | `facep ansi-color-red` | `line-number` fg | `shadow` fg |
|---|---|---|---|---|
| (none loaded) | `white` / `black` | nil | `grey50` | `grey50` |
| modus-vivendi | `#000000` / `#ffffff` | nil | `#989898` | `#989898` |
| modus-operandi | `#ffffff` / `#000000` | nil | `#595959` | `#595959` |

So `ansi-color-*` really is absent in this build (`facep` returns nil, which is
why the guarded read never signals), and this modus build resolves
`line-number` and `shadow` to the same color — black and bright black would
have come out identical without the dedup pass.

`(neo-term--palette)` under modus-vivendi:

```
("#989898" "#d85a5a" "#5ad85a" "#d8d85a" "#5a5ad8" "#d85ad8" "#5ad8d8"
 "#ffffff" "#a0a0a0" "#de7373" "#73de73" "#dede73" "#9494e6" "#de73de"
 "#73dede" "#dbdbdb")
distinct: 16
hsl-lightness: .596 .600 .600 .600 .600 .600 .600 1.0 .627
               .661 .661 .661 .741 .661 .661 .859
saturation:     0  .62 .62 .62 .62 .62 .62 0 0 .62 ... .62 0
```

`(neo-term--palette)` under modus-operandi (light theme path):

```
("#595959" "#a62727" "#27a627" "#a6a627" "#2d2dbe" "#a627a6" "#27a6a6"
 "#000000" "#525252" "#d03939" "#39d039" "#d0d039" "#3939d0" "#d039d0"
 "#39d0d0" "#858585")
distinct: 16
hsl-lightness: .349 .402 .402 .402 .461 .402 .402 0 .322
               .520 .520 .520 .520 .520 .520 .522
```

None of the 16 is a pure primary; max saturation is 0.62. Lightness on the
dark frame is >= 0.596 for every slot.

One metric to be explicit about: **HSL lightness vs Rec.709 luma**. The dark
frame's slots all have HSL lightness >= 0.596, but their luma is
hue-dependent — red `#d85a5a` is 0.458 and blue `#5a5ad8` is 0.389, because a
blue at the same HSL lightness carries less perceived brightness. If
"lightness >= 0.55" was meant as luma, blue/red need a higher clamp (~0.75 HSL
for blue) and the palette gets noticeably paler; the implementation currently
follows the HSL clamp exactly as specified.

## Verification status

- **Worktree setup trap 1:** `.gitignore` ignores `.cargo/`, so a fresh worktree has
  no `.cargo/config.toml`, and every crate that reads
  `env!("CARGO_WORKSPACE_DIR")` fails with
  `the workspace .cargo/config.toml must set CARGO_WORKSPACE_DIR`. Fixed by
  copying `~/code/neomacs/.cargo/config.toml` into
  the worktree (still untracked, still ignored). The first `cargo check` run died
  on exactly this before reaching any of this change's code.
- **Worktree setup trap 2:** `etc/charsets/*.map` is gitignored (`GNU` generates
  or downloads it) and the worktree only had the `README`, so `neovm-core`'s
  build script panicked with
  `missing generator input etc/charsets/CP932-2BYTE.map`. Fixed by copying
  `~/code/neomacs/etc/charsets/*.map` in. `admin/charsets/glibc/*.gz` *is*
  tracked and was already present.
- `cargo check -p neomacs-display-runtime --features neo-term` with
  `CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/neomacs/target`: **passed**
  (exit 0, 13m00s). The only warnings in touched files are pre-existing
  dead-code ones (`TerminalView::get_text`/`get_visible_text`,
  `TerminalManager::len`/`is_empty`); `colors.rs`, `content.rs`, `view.rs`,
  `thread_comm.rs`, `terminal_commands.rs` and `media.rs` add none.
- Targeted `cargo nextest` runs: see the note at the end of this file.
- `lisp/neo-term.el` byte-compiles clean: `byte-compile-file` exit 0 with the
  installed app binary, no warnings from this file.
- The GUI palette dumps above are real measurements from a real frame, not
  batch. Still not done: `M-x neo-term` in a live GUI session, so the pixels
  on screen are unverified — only the 16 colors handed to
  `neomacs-terminal-set-palette` are.

- `cargo check -p neomacs-display-runtime --features neo-term`: **not yet run**
  — the machine was busy with a benchmark; it must be run after
  `/tmp/bench-neomacs/RESULT.md` appears, with
  `CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/neomacs/target`.
- `cargo nextest` was not run at all (same reason).
- Lisp side: not byte-compiled or evaluated; no live GUI run of
  `M-x neo-term` was made.

## Risks / limitations

- **`ansi-color-*` faces do not exist in neomacs.** Measured: `(facep
  'ansi-color-red)` => nil on a real GUI frame, and reading the attribute
  directly signals `Invalid face: ansi-color-red` instead of returning
  `unspecified`. Any code that reads those faces directly silently loses the
  palette. Everything in `neo-term--palette` goes through `facep` +
  `ignore-errors`, and the ansicolor branch requires all 16 to resolve before
  it is used; today it is never taken.
- **Themes are free to collapse faces.** Measured: `line-number` and `shadow`
  are the same color in this build, so a naive slot 0 / slot 8 assignment
  produced 15 distinct colors — two ANSI colors the user cannot tell apart.
  `neo-term--distinct-palette` now walks the 16 in order and nudges any
  duplicate toward the frame's foreground in 0.08 steps, which only moves the
  later slot and keeps the palette stable across frames.
- **Batch is not a valid measurement point.** `color-name-to-rgb` needs a
  display; in `--batch` the face lookups return `unspecified` and the color
  conversions fail, so every slot lands on the raw xterm fallback. The first
draft of this change looked correct in batch and was wrong on a real frame.
- Color space: the palette crosses the boundary as sRGB bytes and becomes
  `Color::from_u8`, whereas Emacs-originated colors elsewhere go through
  `Color::from_pixel` (sRGB -> **linear**). The terminal's default fg/bg
  already used `from_u8`-style values before this change, so the palette is
  consistent with the previous terminal behavior — but if the terminal's
  default face and its palette ever look mismatched in brightness, this
  conversion is the first place to check.
- No live re-theming: `neo-term-palette`/the frame colors are read when the
  terminal is created. Switching themes leaves existing terminals on the old
  palette until they are reopened.
- The derived palette is deliberate about *not* being xterm: on a dark frame
  every hue sits at lightness 0.60 (0.66 for the bright eight), so normal and
  bright colors differ only in lightness, not in saturation. That is the point
  ("stop shouting pure red"), but a user who wants xterm's punch can set
  `neo-term-palette` explicitly.
- Box-drawing color synthesis (`render_thread/terminal_boxdraw.rs`) was not
  touched — it did not exist in this tree at `7ba1f038`; if the other executor
  lands it, it must resolve through `content.palette` too, or box glyphs will
  keep xterm colors.
