//! 拼音音节表。
//!
//! 内置的表是排序好的静态字符串数组，查找走二分，零分配。
//! 只有合法音节才能参与切分，避免把 "zhongguo" 切成 "zho+ngguo" 之类的噪声。

static LIST: &[&str] = &[
    "a", "ai", "an", "ang", "ao", "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng", "bi",
    "bian", "biao", "bie", "bin", "bing", "bo", "bu", "ca", "cai", "can", "cang", "cao", "ce",
    "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen", "cheng", "chi", "chong",
    "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun", "chuo", "ci", "cong", "cou",
    "cu", "cuan", "cui", "cun", "cuo", "da", "dai", "dan", "dang", "dao", "de", "dei", "deng",
    "di", "dia", "dian", "diao", "die", "ding", "diu", "dong", "dou", "du", "duan", "dui", "dun",
    "duo", "e", "ei", "en", "eng", "er", "fa", "fan", "fang", "fei", "fen", "feng", "fo", "fou",
    "fu", "ga", "gai", "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou", "gu",
    "gua", "guai", "guan", "guang", "gui", "gun", "guo", "ha", "hai", "han", "hang", "hao", "he",
    "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang", "hui", "hun", "huo",
    "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu", "ju", "juan",
    "jue", "jun", "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken", "keng", "kong", "kou",
    "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo", "la", "lai", "lan", "lang", "lao",
    "le", "lei", "leng", "li", "lia", "lian", "liang", "liao", "lie", "lin", "ling", "liu", "lo",
    "long", "lou", "lu", "luan", "lun", "luo", "lv", "lve", "ma", "mai", "man", "mang", "mao",
    "me", "mei", "men", "meng", "mi", "mian", "miao", "mie", "min", "ming", "miu", "mo", "mou",
    "mu", "na", "nai", "nan", "nang", "nao", "ne", "nei", "nen", "neng", "ni", "nian", "niang",
    "niao", "nie", "nin", "ning", "niu", "nong", "nou", "nu", "nuan", "nuo", "nv", "nve", "o",
    "ou", "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao", "pie",
    "pin", "ping", "po", "pou", "pu", "qi", "qia", "qian", "qiang", "qiao", "qie", "qin", "qing",
    "qiong", "qiu", "qu", "quan", "que", "qun", "ran", "rang", "rao", "re", "ren", "reng", "ri",
    "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo", "sa", "sai", "san", "sang", "sao",
    "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao", "she", "shei", "shen", "sheng",
    "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang", "shui", "shun", "shuo", "si", "song",
    "sou", "su", "suan", "sui", "sun", "suo", "ta", "tai", "tan", "tang", "tao", "te", "teng",
    "ti", "tian", "tiao", "tie", "ting", "tong", "tou", "tu", "tuan", "tui", "tun", "tuo", "wa",
    "wai", "wan", "wang", "wei", "wen", "weng", "wo", "wu", "xi", "xia", "xian", "xiang", "xiao",
    "xie", "xin", "xing", "xiong", "xiu", "xu", "xuan", "xue", "xun", "ya", "yan", "yang", "yao",
    "ye", "yi", "yin", "ying", "yo", "yong", "you", "yu", "yuan", "yue", "yun", "za", "zai", "zan",
    "zang", "zao", "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang", "zhao", "zhe",
    "zhei", "zhen", "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai", "zhuan", "zhuang",
    "zhui", "zhun", "zhuo", "zi", "zong", "zou", "zu", "zuan", "zui", "zun", "zuo",
];

/// 音节表：只提供「下标 -> 音节」与「音节 -> 下标」两个操作。
pub struct Syllables {
    list: &'static [&'static str],
}

impl Syllables {
    pub fn builtin() -> Self {
        Self { list: LIST }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn at(&self, index: u16) -> &'static str {
        self.list[index as usize]
    }

    pub fn index_of(&self, syllable: &str) -> Option<u16> {
        self.list.binary_search(&syllable).ok().map(|i| i as u16)
    }

    /// 按字节查音节，省掉一次 UTF-8 校验。
    pub fn index_of_bytes(&self, bytes: &[u8]) -> Option<u16> {
        self.list
            .binary_search_by(|probe| probe.as_bytes().cmp(bytes))
            .ok()
            .map(|i| i as u16)
    }

    /// 把一段拼音按「最长合法音节」切成音节序列；切不开返回 `None`。
    ///
    /// 贪心在这里够用：`zhongguo` -> `zhong guo`、`zheshi` -> `zhe shi`，
    /// 而少数贪心切错的串（如 `fangan`）通常有词条直接命中，不依赖这里。
    pub fn split(&self, input: &[u8]) -> Option<Vec<u16>> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < input.len() {
            let limit = self.max_len().min(input.len() - pos);
            let mut take = limit;
            let mut found = None;
            while take >= 1 {
                if let Some(index) = self.index_of_bytes(&input[pos..pos + take]) {
                    found = Some((index, take));
                    break;
                }
                take -= 1;
            }
            let (index, take) = found?;
            out.push(index);
            pos += take;
        }
        Some(out)
    }

    /// 渐进切分，用于给组字串插分隔符。
    ///
    /// 和 `split` 的区别是容忍末尾残段：用户刚敲到一半时（如 `zhe's`），
    /// 剩下的 `s` 还不构成音节，但它得照样显示出来，不能整串切分失败。
    /// 返回每个音节的字节区间，最后一段可能不是合法音节。
    pub fn split_prefix(&self, input: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < input.len() {
            let limit = self.max_len().min(input.len() - pos);
            let mut take = limit;
            let mut found = 0;
            while take >= 1 {
                if self.index_of_bytes(&input[pos..pos + take]).is_some() {
                    found = take;
                    break;
                }
                take -= 1;
            }
            if found == 0 {
                // 剩下的怎么都拼不成音节，整段当残段收尾。
                out.push((pos, input.len() - pos));
                break;
            }
            out.push((pos, found));
            pos += found;
        }
        out
    }

    /// 所有以 `prefix` 开头的音节下标，按表内顺序。
    ///
    /// 末尾残段（如 `ranh` 的 `h`）要用它来找「候选字」：凡是 h 打头的音节
    /// 里的高频单字，都可能正是用户想打的那个字。
    pub fn with_prefix(&self, prefix: &[u8]) -> Vec<u16> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let start = self
            .list
            .partition_point(|syllable| syllable.as_bytes() < prefix);
        let mut out = Vec::new();
        for (offset, syllable) in self.list[start..].iter().enumerate() {
            if !syllable.as_bytes().starts_with(prefix) {
                break;
            }
            out.push((start + offset) as u16);
        }
        out
    }

    /// 最长合法音节长度，用于剪枝。
    pub fn max_len(&self) -> usize {
        6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        let s = Syllables::builtin();
        for pair in LIST.windows(2) {
            assert!(pair[0] < pair[1], "{} 之后是 {}", pair[0], pair[1]);
        }
        assert!(s.len() > 380, "音节表过短：{}", s.len());
    }

    #[test]
    fn lookup_round_trip() {
        let s = Syllables::builtin();
        for (i, syl) in LIST.iter().enumerate() {
            assert_eq!(s.index_of(syl), Some(i as u16));
            assert_eq!(s.at(i as u16), *syl);
        }
    }

    #[test]
    fn split_prefix_tolerates_trailing_fragment() {
        let s = Syllables::builtin();
        let parts = s.split_prefix(b"zhe");
        assert_eq!(parts, vec![(0, 3)]);

        let parts = s.split_prefix(b"zheshi");
        assert_eq!(parts, vec![(0, 3), (3, 3)]);

        // 刚敲到 `zhes` 时，`s` 还不成音节，但必须原样显示。
        let parts = s.split_prefix(b"zhes");
        assert_eq!(parts, vec![(0, 3), (3, 1)]);

        // 每个音节都贪心取最长合法前缀。
        let parts = s.split_prefix(b"zheshiyigeren");
        assert_eq!(parts.len(), 5);
    }

    #[test]
    fn splits_runs_of_syllables() {
        let s = Syllables::builtin();
        let split = s.split(b"zheshi").unwrap();
        assert_eq!(split.len(), 2);
        assert_eq!(s.at(split[0]), "zhe");
        assert_eq!(s.at(split[1]), "shi");
        assert_eq!(s.split(b"qqqq"), None);
    }

    #[test]
    fn rejects_non_syllables() {
        let s = Syllables::builtin();
        assert_eq!(s.index_of("zhong"), Some(s.index_of("zhong").unwrap()));
        assert_eq!(s.index_of("xyz"), None);
        assert_eq!(s.index_of("n"), None);
    }

    #[test]
    fn prefix_lookup_covers_all_openings() {
        let s = Syllables::builtin();
        let all = s.with_prefix(b"h");
        assert!(all.len() > 5, "h 开头的音节应当不止几个：{all:?}");
        for &index in &all {
            assert!(s.at(index).starts_with('h'));
        }
        // `sh` 只是 shi/sha/shou… 这一支，不含 shen 以外的 z/c 音节。
        let sh = s.with_prefix(b"sh");
        assert!(sh.iter().all(|&index| s.at(index).starts_with("sh")));
        assert!(sh.len() > all.len() - 1);
        assert!(s.with_prefix(b"ranh").is_empty(), "没有音节以 ranh 开头");
        assert!(s.with_prefix(b"").is_empty());
    }
}
