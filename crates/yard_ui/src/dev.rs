mod rich_text;

pub use crate::theming::rich_text_keys::bind_rich_text_keys;
pub use rich_text::{
    RichText, RichTextLayout, RichTextLink, SelectableRichText, Span, set_link_opener,
};
