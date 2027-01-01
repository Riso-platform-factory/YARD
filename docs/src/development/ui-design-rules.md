# UI design rules

YARD draws its UI with GPUI and wraps parts of Zed's `ui` crate, but its own parts and its tours do not follow the visual rules that make Zed look coherent. The result looks unfinished:
- cards stretch across the window;
- titles, instructions, and results share one text size;
- menus and popovers use their own sizes and shadows;
- custom controls use fixed pixels.

This page is the set of rules every YARD part and every tour follows. It is written from Zed's `ui` crate at `ddb90e5`, the pin when it was written (the pin is now `51241d4560`): `crates/ui/src/styles` (spacing, typography, color, elevation, animation) and the components and screens built on them (`settings_ui`, `title_bar`, `command_palette`, `picker`, `project_panel`, `welcome`, `onboarding`). The research behind it, with a source for every value, is kept by the lead. Zed's crate is GPL: YARD follows its rules and reuses its components only through `yard_ui`.

## Rules

### Scale

1. **Spacing comes from a named scale, never from raw pixels.**
   - Whitespace, gutters, and gaps use YARD's spacing steps (`yard_ui::Space`). These follow Zed's `DynamicSpacing`: base 2, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48, which move with the UI density (compact, default, comfortable) and the UI font size.
   - Raw `px(..)` is allowed only for:
     - a 1 px line;
     - the text caret, 2 px wide as in Zed's editor;
     - platform geometry (caption buttons, hit zones, client decorations);
     - test fixtures that measure placement.
2. **Text uses the UI font and the type scale.**
   - Body and control labels are 14 px.
   - A prominent line or section title is 16 px.
   - Captions, hints, and status are 12 px.
   - Short metadata is 10 px.
   - A page or card title is a `Headline`, usually the small size.
   - A section heading is drawn as Zed's settings section header (`SettingsSectionHeader`): a small (12 px) muted `Label` with a quiet `border_variant` divider under it, and the heading role. It is quieter than the title, so the title stays the one largest line.
   - Everything else is a `Label`, never a raw string in a `div`.
   - Text that can be too long for its place is cut with an ellipsis, on one line: at its end by default; a path at its start, and a file name or an identifier in its middle, so the part that tells it apart stays (`Label::truncate_start`, `truncate_middle`).
   - IBM Plex Sans stays YARD's UI font. A code font role is added with the first code surface.
3. **Icons use the named sizes:** 10, 12, 14, 16 (default), and 48, with the hit box sized separately from the glyph. Which icons to draw is the next section.

### Icons

Zed draws every icon from one set: `assets/icons/*.svg` with `IconName` in `crates/icons`. These are mostly Lucide icons that Zed's designers have redrawn to its guidelines (`crates/icons/README.md`). YARD uses the same set.

1. **An icon is a `yard_ui::Icon` (or `IconButton`) with a `yard_ui::IconName`, never anything else.** That rules out:
   - text glyphs standing in for icons, such as `›`, `✓`, `×`, `☰`, `−`, `…`, arrows, and emoji;
   - shapes drawn with `div`s (a bar for a minus, a box for a check);
   - an SVG made up for the occasion.
2. **The glyph comes from Zed's set at the pin.**
   - `yard_ui` bundles Zed's `assets/icons/<name>.svg`, byte for byte, for every `IconName` it offers. Zed's assets are GPL, so only `yard_ui` holds them.
   - To add an icon, copy Zed's file and add its `IconName`.
   - Use Zed's name for the same meaning. Typical ones:

     | Meaning | Zed icon |
     |---|---|
     | Submenu | `ChevronRight` |
     | Checked | `Check` |
     | Mixed | `Dash` |
     | Collapsed menu | `Menu` |
     | More | `Ellipsis` |
     | Close | `Close` |
     | Add | `Plus` |
     | Remove or decrement | `Dash` |
     | Expand | `ChevronDown` |
     | Info | `Info` |
     | Warning | `Warning` |
     | Error | `XCircle` |

   - The side bar toggles use Zed's dock and side bar icons, not YARD's own drawings.
3. **A meaning Zed's set does not have** uses the built-in Lucide icon (`icon-set`, #64: Lucide 1.89.0 converted to Zed's 16 px grid, `yard.<name>`); only a meaning neither set has gets a new icon drawn to Zed's guidelines:
   - a 16×16 view box;
   - 1.2 px strokes for outlined icons;
   - the shape kept inside a 12×12 area;
   - `filled` and `outlined` for variants;
   - snake_case file names, and PascalCase `IconName`s.

   The lead approves a new drawing in the review, with a screenshot beside Zed icons.
4. **Every glyph goes through the product icon theme** (`icon-registry`), so a theme that replaces `yard.check` replaces every check.
5. **Color comes from the `icon*` tokens by role:** `icon`, `icon_muted`, `icon_disabled`, `icon_accent`, and status colors. Use them with the sizes in rule 3.
6. **An icon-only control** has an accessible label and a tooltip.
7. **Fixtures:** tours that test icon registration (`icons_tour`) may ship their own SVGs, and these follow rule 3.

### Color and surfaces

4. **Colors come from theme tokens, by role.**
   - **Text:** `text`, `text_muted`, `text_placeholder`, `text_disabled`, and `text_accent`.
   - **Status:** the error, warning, success, and info triplets (foreground, background, border).
   - **Controls:**
     - `element_*` for filled controls;
     - `ghost_element_*` for resting-transparent rows and chrome;
     - hover, active, selected, and disabled each from their own token.
   - **Lines:** `border` for structure, `border_variant` for quiet separators and raised outlines, and `border_focused` for focus.
   - **No raw hex or RGB in drawing code.** Literal colors belong only in theme and palette definitions, in fixtures that register them, in the client decorations' window shadow, which Zed also draws with a fixed color, and in the Windows close button's red, which is the system's.
5. **Surfaces have three levels:**
   - **The window and its panels:** no shadow.
   - **Menus, popovers, and tooltips:** level 2. They use the elevated surface, a large radius, a 1 px `border_variant`, and the level-2 shadow stack.
   - **Dialogs:** level 3, above the optional wash.

   All raised surfaces share one frame (`yard_ui::raised_frame`). Menu, Dropdown, Popover, and Toast do not invent their own radius or shadow.

### Components

6. **Choose a component by purpose.**
   - **Buttons:**
     - `Button` for a named action;
     - `IconButton` for a compact recognizable action, with an accessible label and a tooltip;
     - `ButtonLike` only for a genuinely custom control.
   - **Button styles:**
     - Subtle is the default;
     - Filled marks the one principal action of a group;
     - Transparent is for quiet utility chrome;
     - Tinted shows a selected emphasis or a meaning.
   - **Button sizes:** 22 px by default, 18 compact, 28 medium, 32 large. Buttons take their content's width unless a bounded column calls for full width (`full_width(true)`). A label that can be long (a name from data) is `truncate(true)`, cut at its end with an ellipsis; a fixed label never is. A button that waits for a result is `loading(true)`: it keeps its width, its focus, and its tab stop, shows a spinner in place of its start icon (a button without one shows the spinner in place of its label, which keeps its space), and takes no clicks; the caller says what it waits for in the label ("Saving…"), which stays the accessible name, since busy is not announced as a state.
7. **Repeated rows are lists.** Selectable entries use `ListItem` with its start and end slots, `ListHeader`, and `ListSeparator`; never hand-built rows in `div`s.
8. **Menus share one row specification.** The context menu, the app menu bar's menus, and the dropdown use the same entry, header, and separator metrics, scaled with density and UI font. That single specification serves drawing, hit testing, scrolling, accessibility bounds, and submenu placement.
   - Rows are dense, with an inset hover treatment, and have reserved leading and trailing slots.
   - Key hints come from the live keymap in the row's focus context.
   - The app menu bar's top-level buttons are Small Subtle buttons with 4 px gaps, as in Zed's title bar.
9. **The control matches the value.**
   - Checkbox for independent or mixed choices.
   - Switch for a binary setting in a settings row.
   - A toggle-button group for a few adjacent modes.
   - Radio group for exclusive choices.
   - Dropdown for many options.
   - Custom controls (Checkbox, Radio, Slider, NumberField steppers) draw their marks, tracks, and thumbs from the scale, not from fixed pixels, and keep YARD's keyboard focus rings.
10. **Messages use the right signal.**
    - An `Indicator` is a small mark.
    - A banner or callout is a persistent message near its cause.
    - A toast announces a transient event.

### Layout

11. **Rows and groups have a rhythm.**
    - 2–4 px around related chrome controls.
    - 4 px between a caption and its control, or a result and its label.
    - 8 px between neighbouring controls.
    - 12–16 px between groups.
    - 24 px between sections.

    `h_flex` and `v_flex` add no gap, so every stack names its gap.
12. **Content is bounded.**
    - A card or form is a start-aligned column of bounded width, and does not stretch across the window.
    - Text and viewports take the flexible space.
    - Fields are as wide as they need to be inside that column.
    - At narrow widths, rows wrap and columns stack; the main action stays reachable.
13. **Forms and settings put a label beside or above its control.**
    - **Settings row:** a label block (with a small muted description under it) and a trailing intrinsic control.
    - **Text entry:** the caption, field, and hint stacked together.
    - **Fields:** framed, with the shared field height, an 8 px horizontal and 4 px vertical inset, and the focused border.
      A `TextInput` or `TextArea` placed in `TextField::frame(focused, cx)` draws no keyboard ring of its own while the frame's editor has focus, so the field shows focus once, by the frame. Pass `focused` for the field's own editor only. An independent input in popup content under the frame keeps its ring.
14. **Dialogs and pickers keep their header and footer visible and scroll only the body.**

### States and motion

15. **States are distinct.**
    - Hover, pressed, selected, keyboard focus, and disabled each look different.
    - Selection does not depend on focus.
    - Disabled controls are drawn disabled, refuse activation, and are marked disabled for screen readers.
    - YARD keeps its keyboard focus rings, which are stronger than Zed's default.
16. **Motion is short and optional.** Animations last 50, 150, or 300 ms, and an entrance takes 150 ms with ease-out. With reduced motion, nothing animates.

## A tour card

Every tour in `examples/` draws its card the same way:
1. **The card:** a start-aligned card in the region it belongs to. It has a 16 px inset and a bounded width, and draws a quiet `border_variant` edge only when the card needs a boundary.
2. **The title:** a small `Headline` naming the feature. At most one small muted line says what to do.
3. **Groups:** each case group has a section heading (rule 2), its controls in an intrinsic row or a bounded column, and its result in a small muted status line next to it.
4. **Spacing:** 12–16 px between groups and 8 px between controls. A tour has at most one Filled button.
5. **Test-only parts:** test fixtures, diagnostics, and deliberately odd states sit in their own labelled group, and keep their parameters, side effects, selectors, and accessibility.
6. **Length:** a card taller than its region scrolls inside the region. When a control takes keyboard focus, its whole group (heading, controls, and status line) is scrolled into view, or the control itself when the group is taller than the region. A group's status line sits with its group, so it is seen while its controls are used.

`yard_ui` provides the pieces for this: a card, a section header, a form row, an action row, and a status line. They are built on `Headline`, `Label`, and the spacing steps, so a tour composes them instead of styling `div`s.

A screen reader reads the card as it is seen: the title (`Headline`) is a heading, a status line is text that announces its changes politely, and the window's main landmark is named by the card's title (a tour registers it with `register_title`), never by a node id. Headlines and status lines built in a loop or a shared helper take an `.id(...)` from their data, since two accessibility nodes cannot share an id. A status that a parent already announces (the file drop zone) is plain text inside it.

## Review checklist

A reviewer of any YARD screen answers these questions:
- Does the screen have one clear title, with instructions, hints, and status quieter than it?
- Do the spacing and text sizes come from the scale, and do they follow the UI font and density?
- Are padding within a row, between rows, and between groups clearly different?
- Do labels, controls, and trailing slots stay aligned when text gets longer, for example in Vietnamese?
- Do controls take their content's width, or fill a deliberately bounded column?
- Does a narrow window wrap or scroll, with the main action still reachable?
- Are repeated entries lists, menus, or tabs?
- Do colors come from tokens by role, with no raw hex?
- Do menus and popovers, dialogs, and panels read as different levels?
- Is every icon a Zed icon through `yard_ui::Icon`, with no text glyph, emoji, or drawn shape in its place?
- Are icon sizes named, with hit boxes, accessible names, and tooltips?
- Is there at most one principal action, with the rest quiet?
- Are hover, pressed, selected, focus, and disabled distinct, and is disabled also refused and announced?
- Are shortcuts from the live keymap, in a trailing slot?
- Was the screen looked at in One Dark and One Light, at a larger UI font, and with the keyboard only?

**Inspect it.** In a debug build of `cargo run -p yard dev`, `cmd-alt-i` (`ctrl-alt-i` on Linux and Windows) opens GPUI's inspector: pick an element to see its size, its bounds, and the line of code that made it. Applications built on YARD do not have it.

## Checks

- **A source check** runs over `examples/*/src` and `yard_ui`'s drawing code (`cargo test -p yard --test ui_rules`). It refuses:
  - raw pixels: `px(<number>)`, `px` of a numeric constant, `Pixels(..)`, `Pixels::from(..)`, and aliases of `px`;
  - literal colors: `rgb`, `rgba`, `hsla`, `Hsla { .. }`, hex strings and color literals, `black()`, and `white()`;
  - ad hoc text sizes: `.text_size(..)`, `.text_xs()` and its siblings, and a literal `.line_height(..)`;
  - text glyphs used as icons (`app/yard/tests/ui_rules_icons.rs`), and SVG files in `yard_ui`'s icon assets that differ from Zed's file of the same name at the pin (`crates/yard_ui/tests/icon_assets.rs`).

  Only the files that define the scale and the themes are exempt as a whole. Every other allowed case (rule 1's list, rule 4's list) is marked where it is, with `// ui-rules: <reason>` on the line or the line above it.
- **Layout tests** check the menu row, separator, and submenu metrics, control rows, field insets, and the tour card template, at compact, default, and comfortable density, and at a larger UI font (`crates/yard_ui/tests/ui_rules.rs`, `app/yard/tests/tour_cards*.rs`).
- **Screenshots:** `examples/ui_gallery` has a page per component, each showing its variants and states, and cases that open a menu with its submenu, a popover, and a dropdown. `cargo xtask gallery-baseline` renders every page and open surface headless, in One Light and One Dark, into `examples/ui_gallery/baseline/<appearance>/<page>.png`. These images are the visual baseline: a change to the kit is reviewed against them, and the baseline is captured again in the same change.

## Work

This is roadmap row #80, `ui-design-rules`. It has three parts, all done:
- **A, the kit:**
  - the spacing and type roles in `yard_ui`;
  - the shared raised frame;
  - the single menu row specification;
  - custom controls drawn from the scale;
  - the card pieces;
  - the icons: the glyphs in menus (`›`, `✓`) and the collapsed menu bar (`☰`) and the drawn stepper dash become Zed icons, and the four side bar toggles drawn for YARD become Zed's.
- **B, the tours:** every tour moved to the card template, starting with `context_menu`, `app_menu_bar`, and `form_controls`.
- **C, the check:** the source check and the gallery baseline.

## Not in this slice

- A code font role, until the first code surface needs one.
- New components that no screen uses yet, such as Banner and Callout. They are added when a screen needs one.
