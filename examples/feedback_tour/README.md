# Feedback tour

This tour exercises `feedback` (#65): `ProgressBar` and `Spinner` (part A), `Callout`, `Badge`, and `EmptyState` (part B), and the toast queue (part C).

In `cargo run -p yard dev` it is the **Feedback** tab: open it from the Tours list, or with **Tours: Open Feedback** in the command palette. It does nothing until its tab is first selected. `FEEDBACK_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Feedback". An unknown case logs a `WARN` and draws nothing.

## Running it

```sh
FEEDBACK_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-feedback`) so your real files are never touched. To see reduced motion, set `{"accessibility": {"reduce_motion": "on"}}` in that home's `config/settings.json` (see `docs/src/development/a11y-preferences.md`), or turn on Reduce motion in the system settings.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `progress` | Press "Advance" a few times; watch the indeterminate bar and the spinners; then run again with reduced motion on, and switch it while the card is shown. | The bar fills from empty to complete with its percentage; the indeterminate bar's segment crosses the track every two seconds and the spinners turn. With reduced motion on, nothing moves: the segment rests in the middle and the spinners stand still, each with its label. |
| `messages` | Look at the callouts in One Dark and One Light; press a callout's action and dismiss one; press "Show details" and Copy on the error; narrow the window. | Four callouts (information, success, warning, error) with their icons and theme colors; the action works; dismiss removes its callout. Badges read 0, 1, 99, and 99+. An empty state for a first use (with a button) and one for no results. Text wraps in a narrow window. The error's details show three lines and scroll; Copy writes its title and whole body to the clipboard and shows a check. |
| `queue` | Press "Send three"; hover the visible toast; press "Send with follow-up" and use its action; press "Send 25", then "Send 25 infos and an error"; press "Send long error" and make the window small; open the command palette and run Focus Toast, then `tab` and `escape`. | Toasts appear one at a time in order, each for ten seconds from when it appears, an error for thirty; hovering pauses the visible one. The follow-up toast waits at the end of the queue. Of 25, at most 20 wait, and the oldest waiting ones are dropped (`info`). The error sent after 25 others is the next one shown. The long error wraps and scrolls, every button stays in the window, and Copy writes the whole message. Focus Toast moves focus to the toast's button; `escape` closes it and focus returns. The status line shows how many wait. `toast-enqueue{kind, waiting}`; no message text in the log. |
| Accessibility (with `progress` and `messages`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | Progress indicators with their labels, values for determinate ones; callouts as groups, the announced ones with their whole text; badges with the full count; each toast announced once when it appears. |
