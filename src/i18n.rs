use std::{borrow::Cow, cell::Cell, fmt};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Language {
    #[default]
    Chinese,
    English,
}

impl Language {
    pub fn text<'a>(self, chinese: &'a str, english: &'a str) -> &'a str {
        match self {
            Self::Chinese => chinese,
            Self::English => english,
        }
    }

    /// Error chains format their context through Display, including on worker threads.
    pub fn diagnostic(self, error: &anyhow::Error) -> String {
        let previous = DISPLAY_LANGUAGE.replace(self);
        let result = format!("{error:#}");
        DISPLAY_LANGUAGE.set(previous);
        result
    }
}

thread_local! {
    static DISPLAY_LANGUAGE: Cell<Language> = const { Cell::new(Language::Chinese) };
}

type Label = Cow<'static, str>;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Text {
    Verbatim(Label),
    Localized(Label, Label),
}

impl Text {
    pub fn pair(zh: impl Into<Label>, en: impl Into<Label>) -> Self {
        Self::Localized(zh.into(), en.into())
    }

    pub fn literal(text: impl Into<Label>) -> Self {
        Self::Verbatim(text.into())
    }

    pub fn get(&self, language: Language) -> &str {
        match self {
            Self::Verbatim(text) => text,
            Self::Localized(zh, en) => language.text(zh, en),
        }
    }

    pub fn compose(f: impl Fn(Language) -> String) -> Self {
        Self::pair(f(Language::Chinese), f(Language::English))
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.get(DISPLAY_LANGUAGE.get()))
    }
}

impl std::error::Error for Text {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_language_preserves_error_details_and_source_text() {
        let source_name = "肺窗";
        let error = anyhow::Error::msg(Text::literal(source_name))
            .context(Text::pair("图块读取失败", "Couldn’t load image tile"));
        assert_eq!(
            Language::English.diagnostic(&error),
            "Couldn’t load image tile: 肺窗"
        );
        assert_eq!(Language::Chinese.diagnostic(&error), "图块读取失败: 肺窗");
    }
}
