//! 中文模式下把半角标点换成全角。
//!
//! 只换标点：字母与数字不碰，数字组字时是选词键。引号成对，靠状态记着下一个
//! 该是开还是闭。
//!
//! 翻页用的 `-`、`+`、`=` 不在此替换，不组字时保持半角，以免与翻页手势冲突。

/// 引号开闭状态：`"` 与 `'` 各管一对。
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

    /// 换成中文标点；无需替换时返回 `None`，由调用方原样放行。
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

    /// 字母、数字、翻页键均不替换。
    #[test]
    fn letters_digits_and_page_keys_pass_through() {
        let mut punct = Punct::new();
        for text in ["a", "Z", "1", "9", "-", "+", "=", " ", ""] {
            assert_eq!(punct.map(text), None, "{text:?} 不该被换");
        }
    }
}
