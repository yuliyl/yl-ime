//! 中文模式下把半角标点换成全角。
//!
//! 只换标点：字母、数字一概不碰，数字在组字时是选词键，不组字时也不该变成
//! 全角数字。引号是一对，靠状态记着下一个该是开还是闭，和 Win11 一致。
//!
//! 翻页用的 `-`、`+`、`=` 不在这里换：它们组字时是翻页键，不组字时保持
//! 半角，免得和翻页手势打架。

/// 引号的开闭状态：中文里 `"` 与 `'` 各管一对。
pub struct Punct {
    /// 下一个双引号是不是开引号。
    double_open: bool,
    /// 下一个单引号是不是开引号。
    single_open: bool,
}

impl Default for Punct {
    fn default() -> Self {
        Self::new()
    }
}

impl Punct {
    pub fn new() -> Self {
        // 一开始总是先出开引号。
        Self {
            double_open: true,
            single_open: true,
        }
    }

    /// 换成中文标点；不是要换的字符就返回 `None`，交给调用方原样放行。
    pub fn map(&mut self, text: &str) -> Option<&'static str> {
        Some(match text {
            "," => "，",
            "." => "。",
            "!" => "！",
            "?" => "？",
            ":" => "：",
            ";" => "；",
            "(" => "（",
            ")" => "）",
            "[" => "【",
            "]" => "】",
            "{" => "｛",
            "}" => "｝",
            "<" => "《",
            ">" => "》",
            "\\" => "、",
            "|" => "｜",
            "~" => "～",
            "$" => "￥",
            "^" => "……",
            "\"" => self.double(),
            "'" => self.single(),
            _ => return None,
        })
    }

    /// 双引号一次开一次闭，交替出现。
    fn double(&mut self) -> &'static str {
        let quote = if self.double_open { "“" } else { "”" };
        self.double_open = !self.double_open;
        quote
    }

    /// 单引号同理。
    fn single(&mut self) -> &'static str {
        let quote = if self.single_open { "‘" } else { "’" };
        self.single_open = !self.single_open;
        quote
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_punctuation_becomes_full_width() {
        let mut punct = Punct::new();
        assert_eq!(punct.map(","), Some("，"));
        assert_eq!(punct.map("."), Some("。"));
        assert_eq!(punct.map("!"), Some("！"));
        assert_eq!(punct.map("?"), Some("？"));
        assert_eq!(punct.map(":"), Some("："));
        assert_eq!(punct.map("("), Some("（"));
        assert_eq!(punct.map(")"), Some("）"));
        assert_eq!(punct.map("\\"), Some("、"));
    }

    #[test]
    fn quotes_alternate() {
        let mut punct = Punct::new();
        assert_eq!(punct.map("\""), Some("“"));
        assert_eq!(punct.map("\""), Some("”"));
        assert_eq!(punct.map("\""), Some("“"));
        assert_eq!(punct.map("'"), Some("‘"));
        assert_eq!(punct.map("'"), Some("’"));
    }

    /// 字母、数字、翻页键都不换，调用方要原样放行。
    #[test]
    fn letters_digits_and_page_keys_pass_through() {
        let mut punct = Punct::new();
        for text in ["a", "Z", "1", "9", "-", "+", "=", " ", ""] {
            assert_eq!(punct.map(text), None, "{text:?} 不该被换");
        }
    }
}
