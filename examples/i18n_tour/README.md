# i18n tour

Run `I18N_TOUR=1 cargo run -p yard dev` to open the tour card. Use a test profile if you want to keep your usual language setting. The tour writes `language.locale` to `settings.json`.

In `cargo run -p yard dev` it is the **Localization** tab: open it from the Tours list, or with **Tours: Open Localization** in the command palette. It does nothing until its tab is first selected. `I18N_TOUR=<case>` opens its tab on that case at startup.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

1. Click **Change language** until the card shows English (`en`). Check the greeting, the personalized greeting with Linh, and the counts `0 items`, `1 item`, `2 items`, and `5 items`.
2. Click again to select Vietnamese (`vi`). The card redraws immediately. Check **Xin chào**, **Chào mừng Linh!**, and the counts `0 mục`, `1 mục`, `2 mục`, and `5 mục`.
3. Open **Tệp** and **Xem** and check items such as **Cửa sổ mới**. Open the command palette with Command–Shift–P or Ctrl–Shift–P. Check **Chạy lệnh…**, then type an unmatched query and check **Không có kết quả**.
4. Open the settings editor with Command–comma or Ctrl–comma. Check **Cài đặt**, **Ngôn ngữ**, and **Mã ngôn ngữ**. Select **Ngôn ngữ**, change the language to `en` and press Enter. Check that the open editor and the menus switch to English.
5. In Vietnamese, click **Hiện thông báo** and inspect the toast dismiss button with a screen reader. Its accessible name is **Bỏ qua** in Vietnamese and **Dismiss** in English. The toast button uses platform text from `yard_ui`.
6. From Vietnamese, click the language button again and check that it displays the system choice and the resolved language. Check that `language.locale` is `null` in `settings.json`. The next click selects English.
