//! Native text fixtures; Markdown never fetches images or executes HTML.
pub const DOCUMENT: &str = concat!(
    "# A Markdown report\n\n",
    "[Refused link](javascript:alert(1))\n\n| Wide1 | Wide2 | Wide3 | Wide4 | Wide5 | Wide6 | Wide7 | Wide8 |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n| Wide first column content | Wide second column content | Wide third column content | Wide fourth column content | Wide fifth column content | Wide sixth column content | Wide seventh column content | Wide eighth column content |\n\n",
    "## Progress\n\n### Next steps\n\n#### Details\n\n##### Notes\n\n###### Quiet notes\n\nA paragraph with *emphasis*, **strong text**, ~~strikethrough~~, and `inline code`. Read the [guide](https://example.com/guide) or visit https://example.com. Use Vec<String> as literal text.\n\n- Outer item\n  - Middle item\n    - Inner item\n\n5. Fifth item\n6. Sixth item\n\n+ [x] Finished task\n+ [ ] Pending task\n\n> Outer quote\n>\n> > Nested quote\n\n```rust\nlet report = [\"This deliberately long code line is wider than the bounded Markdown card so it can be scrolled horizontally\", \"another entry in the report\", \"and one more entry\"];\nprintln!(\"report\");\n```\n\n| Left | Center | Right |\n| :--- | :---: | ---: |\n| Alpha | Middle | 42 |\n| Beta | Value | 100 |\n\n---\n\n![Diagram alt text](https://example.com/diagram.png)\n\nA hard line break  \ncontinues here."
);

pub const STREAM: &[&str] = &[
    "# Streaming reply\n\n",
    "This reply arrives in small chunks. It explains how a report grows while the reader can still select, copy, and follow its links. ",
    "The earlier blocks keep their layouts and accessibility identities, so the document stays stable as new words arrive.\n\n",
    "```rust\nlet first = 1;",
    "\nlet second = 2;",
    "\nlet third = first + second;",
    "\nprintln!(\"the reply continues to grow\");\n```\n\n",
    "| Item | Status |\n",
    "| --- | --- |\n",
    "| Parser | Ready |\n",
    "| Selection | Ready |\n",
    "| Accessibility | Ready |\n",
    "\nThe reply is complete. The table arrived row by row, and the open code fence grew across several timer ticks. You can select text across all these blocks and copy the result as plain text.\n",
];
