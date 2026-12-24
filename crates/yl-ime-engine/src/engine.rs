//! 引擎主体：一次输入 -> 一次候选刷新，状态全部留在本结构里。
//!
//! 匹配规则（比「全拼 / 简拼」两种独立模式更宽松，也更接近主流输入法）：
//! 词库中一条词的每个音节，都可以用「完整音节」或「音节前缀（至少 1 个字母）」
//! 去消费输入；输入必须被完整消费；词库中没被消费到的音节算「缺省音节」。
//! 于是 "nihao"、"nih"、"nh"、"n" 都能命中「你好」，只是排序不同。

use crate::dict::{Dict, BEST_DEPTH};
use crate::syllable::Syllables;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Chinese,
    English,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub word: String,
    pub pinyin: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// 词库中没被输入消费到的音节数，越小越贴合。
    missing: u16,
    /// 用简拼（只打了音节前缀）的音节数，越小越贴合。
    abbrev: u16,
    /// 词频，越大越靠前，所以用 `Reverse` 参与升序排序。
    freq: std::cmp::Reverse<u32>,
    /// 词长，同频时短词优先。
    len: u32,
    /// 词库内序号，兜底保证稳定。
    order: u32,
}

const MAX_BUFFER: usize = 24;

/// 一页候选的个数：与候选窗一页画几个、数字键 1..=7 能选到哪几个对齐。
pub const PAGE: usize = 7;

/// 一次准备几页候选。翻到最后一页还能翻回来，但不会为了翻页把词库全搬出来。
const PAGES: usize = 6;

pub struct Engine {
    syllables: Syllables,
    dict: Dict,
    mode: Mode,
    buffer: String,
    candidates: Vec<Candidate>,
    /// 当前停在第几页；候选池是整份，翻页只是挪窗口。
    page: usize,
    /// 当前页里选中第几个。
    selected: usize,
    limit: usize,
}

impl Engine {
    pub fn new(limit: usize) -> Self {
        let syllables = Syllables::builtin();
        let dict = Dict::builtin(&syllables);
        Self {
            syllables,
            dict,
            mode: Mode::Chinese,
            buffer: String::new(),
            candidates: Vec::new(),
            page: 0,
            selected: 0,
            limit: limit.max(1),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            Mode::Chinese => Mode::English,
            Mode::English => Mode::Chinese,
        };
        self.clear();
    }

    pub fn buffer(&self) -> &str {
        &self.buffer
    }

    /// 组字串的展示形式：按音节插 `'` 分隔，如 `zhe'shi'yi'ge'ren`。
    ///
    /// 输入未完成时末尾残段照常显示（`zhe's`），不会因为切不开就整串消失。
    /// 这个串只用于 preedit 显示，匹配与上屏仍用 `buffer()` 的原始字母。
    pub fn preedit(&self) -> String {
        if self.buffer.is_empty() {
            return String::new();
        }
        let parts = self.syllables.split_prefix(self.buffer.as_bytes());
        let mut out = String::with_capacity(self.buffer.len() + parts.len());
        for (i, (start, len)) in parts.iter().enumerate() {
            if i > 0 {
                out.push('\'');
            }
            out.push_str(&self.buffer[*start..*start + *len]);
        }
        out
    }

    /// 当前这一页的候选。
    ///
    /// 引擎内部握着整份候选池，对外只交出一页：候选窗、数字键选词、上下
    /// 移动都是页内语义，翻页改的是页号。
    pub fn candidates(&self) -> &[Candidate] {
        let start = self.page_start();
        let end = (start + self.limit).min(self.candidates.len());
        &self.candidates[start..end]
    }

    /// 当前页的起点在候选池里的下标。
    fn page_start(&self) -> usize {
        (self.page * self.limit).min(self.candidates.len())
    }

    /// 一共有几页；没有候选时算一页，免得调用方到处判空。
    pub fn page_count(&self) -> usize {
        self.candidates.len().div_ceil(self.limit).max(1)
    }

    /// 当前页号，从 0 开始。
    pub fn page(&self) -> usize {
        self.page
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn composing(&self) -> bool {
        !self.buffer.is_empty()
    }

    pub fn dict_len(&self) -> usize {
        self.dict.len()
    }

    /// 吃掉一个可组字的字符。返回 false 表示引擎不想要这个字符（前端应原样放行）。
    pub fn push_letter(&mut self, c: char) -> bool {
        let is_letter = c.is_ascii_alphabetic();
        if !is_letter {
            return false;
        }
        if self.buffer.chars().count() >= MAX_BUFFER {
            return false;
        }
        if self.mode == Mode::English {
            return false;
        }
        self.buffer.push(c.to_ascii_lowercase());
        self.refresh();
        true
    }

    /// 退格。返回 false 表示没有可删的内容，前端应把按键放行给应用。
    pub fn backspace(&mut self) -> bool {
        if self.buffer.pop().is_none() {
            return false;
        }
        self.refresh();
        true
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.candidates.clear();
        self.page = 0;
        self.selected = 0;
    }

    /// 页内上下移动一个候选，到头绕回另一端。
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.candidates().len() as isize;
        if len == 0 {
            return;
        }
        let mut next = self.selected as isize + delta;
        if next < 0 {
            next = len - 1;
        } else if next >= len {
            next = 0;
        }
        self.selected = next as usize;
    }

    /// 向后翻一页；已经在最后一页就不动。
    pub fn page_down(&mut self) {
        self.turn_page(1);
    }

    /// 向前翻一页；已经在第一页就不动。
    pub fn page_up(&mut self) {
        self.turn_page(-1);
    }

    /// 翻页不绕回：到第一页就不再往前，到最后一页就不再往后。
    /// 候选窗尾部的箭头在到头时会灰掉，这时候按键也该什么都不做。
    fn turn_page(&mut self, delta: isize) {
        if self.candidates.is_empty() {
            return;
        }
        let last = self.page_count().saturating_sub(1) as isize;
        let next = (self.page as isize + delta).clamp(0, last) as usize;
        if next == self.page {
            return;
        }
        self.page = next;
        self.selected = 0;
    }

    /// 页内选词：`index` 是当前页里的序号，与数字键 1..=7 对应。
    pub fn select(&mut self, index: usize) {
        if index < self.candidates().len() {
            self.selected = index;
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.candidates().get(self.selected).map(|c| c.word.as_str())
    }

    /// 取出当前候选并清空状态，供前端 commit。
    pub fn take_selected(&mut self) -> Option<String> {
        let word = self.candidates().get(self.selected)?.word.clone();
        self.clear();
        Some(word)
    }

    fn refresh(&mut self) {
        self.candidates.clear();
        self.page = 0;
        self.selected = 0;
        if self.buffer.is_empty() {
            return;
        }

        let input = self.buffer.as_bytes();
        let mut hits: Vec<(Rank, u32)> = Vec::new();
        self.walk(self.dict.root(), input, 0, 0, &mut hits);
        hits.sort_by_key(|a| a.0);

        let pool = self.pool_size();
        let mut taken: Vec<u32> = Vec::new();
        for &(_, index) in &hits {
            if self.candidates.len() >= pool {
                break;
            }
            // 同一词条可能从不同切分路径各命中一次，排序后保留最优的那条。
            if taken.contains(&index) {
                continue;
            }
            taken.push(index);
            let entry = &self.dict.entries[index as usize];
            self.candidates.push(Candidate {
                word: entry.word.to_string(),
                pinyin: self.pinyin_of(&entry.syllables),
            });
        }

        // 词条命中不足时，用音节切分把输入拆成单字再拼起来，
        // 这样词库没收录的连写（如 "zheshi" 的 "这是"）也能出候选。
        let need = self.pool_size().saturating_sub(self.candidates.len());
        if need > 0 {
            let extra = self.composed_candidates(input, need);
            self.candidates.extend(extra);
        }
    }

    /// 沿音节前缀树下探，收集所有能消费掉整段输入的词条。
    ///
    /// 一个音节可以吃「完整音节」或「至少 1 个字母的前缀」，所以每个子节点
    /// 都要试 1..=最长可吃长度；走到输入末尾时，整棵子树的词都算命中。
    fn walk(&self, node: u32, input: &[u8], pos: usize, abbrev: u16, hits: &mut Vec<(Rank, u32)>) {
        if pos == input.len() {
            self.collect(node, abbrev, hits);
            return;
        }
        let remaining = input.len() - pos;
        for &(syllable, child) in self.dict.children(node) {
            let bytes = self.syllables.at(syllable).as_bytes();
            let max_take = bytes.len().min(remaining);
            for take in 1..=max_take {
                if input[pos..pos + take] == bytes[..take] {
                    let partial = u16::from(take < bytes.len());
                    self.walk(child, input, pos + take, abbrev + partial, hits);
                }
            }
        }
    }

    /// 收集某节点下所有结束的词条。浅层节点直接用它预存的高频候选，
    /// 深层子树本来就很窄，现场遍历即可。
    fn collect(&self, node: u32, abbrev: u16, hits: &mut Vec<(Rank, u32)>) {
        let depth = self.dict.depth(node);
        if depth <= BEST_DEPTH {
            for &index in self.dict.best(node) {
                self.push_hit(index, depth, abbrev, hits);
            }
        } else {
            let mut ids = Vec::new();
            self.dict.collect_subtree(node, &mut ids);
            for index in ids {
                self.push_hit(index, depth, abbrev, hits);
            }
        }
    }

    /// 把一个命中的词条折算成排序用的 `Rank`。
    fn push_hit(&self, index: u32, depth: u16, abbrev: u16, hits: &mut Vec<(Rank, u32)>) {
        let entry = &self.dict.entries[index as usize];
        let missing = (entry.syllables.len() as u16).saturating_sub(depth);
        hits.push((
            Rank {
                missing,
                abbrev,
                freq: std::cmp::Reverse(entry.freq),
                len: entry.word.chars().count() as u32,
                order: index,
            },
            index,
        ));
    }

    /// 某个音节下最高频的几个单字。
    fn top_singles(&self, syllable: u16, take: usize) -> Vec<&str> {
        self.dict
            .singles(syllable)
            .iter()
            .take(take)
            .map(|&index| self.dict.entries[index as usize].word.as_ref())
            .collect()
    }

    /// 所有以 `prefix` 开头的音节里最高频的几个单字，用于末尾残段。
    fn top_singles_with_prefix(&self, prefix: &[u8], take: usize) -> Vec<&str> {
        let mut best: Vec<(u32, &str)> = Vec::new();
        for syllable in self.syllables.with_prefix(prefix) {
            for &index in self.dict.singles(syllable) {
                let entry = &self.dict.entries[index as usize];
                best.push((entry.freq, entry.word.as_ref()));
            }
        }
        best.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        best.truncate(take);
        best.into_iter().map(|(_, word)| word).collect()
    }

    /// 候选池的上限：页数乘以每页个数。
    fn pool_size(&self) -> usize {
        self.limit.saturating_mul(PAGES)
    }

    /// 把音节下标拼成带空格的拼音串，用于候选窗展示。
    fn pinyin_of(&self, syllables: &[u16]) -> String {
        let mut pinyin = String::new();
        for (i, &syllable) in syllables.iter().enumerate() {
            if i > 0 {
                pinyin.push(' ');
            }
            pinyin.push_str(self.syllables.at(syllable));
        }
        pinyin
    }

    /// 兜底候选：把输入切成音节，每个音节取最高频的若干单字，再组合成词。
    ///
    /// 生成顺序是「首选组合 -> 逐个替换靠后的音节」，这样 `zheshi`
    /// 会先出「这是」，再出「这事」「这时」…
    ///
    /// 末尾允许是残段：`ranh` 里的 `h` 还没打成音节，就从所有 h 开头的
    /// 音节里挑高频单字来拼，这样打到一半候选窗也是满的，不会只剩一条。
    fn composed_candidates(&self, input: &[u8], need: usize) -> Vec<Candidate> {
        let parts = self.syllables.split_prefix(input);
        if parts.is_empty() {
            return Vec::new();
        }
        // 每个音节最多取 3 个单字，避免组合爆炸。
        let mut per_part: Vec<Vec<&str>> = Vec::with_capacity(parts.len());
        let mut partial = false;
        for (i, &(start, len)) in parts.iter().enumerate() {
            let bytes = &input[start..start + len];
            let singles = match self.syllables.index_of_bytes(bytes) {
                Some(syllable) => self.top_singles(syllable, 3),
                // 只有末尾才可能是残段：中间那段拼不成音节，说明整串拼不出来。
                None if i + 1 == parts.len() => {
                    partial = true;
                    self.top_singles_with_prefix(bytes, 3)
                }
                None => return Vec::new(),
            };
            if singles.is_empty() {
                return Vec::new();
            }
            per_part.push(singles);
        }
        // 单个音节又打全了：词库的单字已经全列出来了，不用再拼。
        if per_part.len() < 2 && !partial {
            return Vec::new();
        }

        let pinyin = parts
            .iter()
            .map(|&(start, len)| {
                let bytes = &input[start..start + len];
                match self.syllables.index_of_bytes(bytes) {
                    Some(syllable) => self.syllables.at(syllable).to_owned(),
                    None => String::from_utf8_lossy(bytes).into_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut out = Vec::new();
        let mut chosen: Vec<usize> = vec![0; per_part.len()];
        loop {
            let word: String = chosen
                .iter()
                .enumerate()
                .map(|(i, &k)| per_part[i][k])
                .collect();
            let duplicate = self.candidates.iter().any(|c| c.word == word)
                || out.iter().any(|c: &Candidate| c.word == word);
            if !duplicate {
                out.push(Candidate {
                    word,
                    pinyin: pinyin.clone(),
                });
                if out.len() >= need {
                    return out;
                }
            }
            // 从最后一个音节开始往前推进下标，进满就进位。
            let mut pos = chosen.len();
            loop {
                if pos == 0 {
                    return out;
                }
                pos -= 1;
                chosen[pos] += 1;
                if chosen[pos] < per_part[pos].len() {
                    for k in chosen.iter_mut().skip(pos + 1) {
                        *k = 0;
                    }
                    break;
                }
                chosen[pos] = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::new(8)
    }

    fn top(engine: &Engine) -> Vec<&str> {
        engine
            .candidates()
            .iter()
            .map(|c| c.word.as_str())
            .collect()
    }

    #[test]
    fn full_pinyin_two_syllables() {
        let mut e = engine();
        for c in "nihao".chars() {
            assert!(e.push_letter(c));
        }
        assert_eq!(e.buffer(), "nihao");
        assert_eq!(top(&e).first(), Some(&"你好"));
    }

    #[test]
    fn single_syllable_prefers_common_char() {
        let mut e = engine();
        e.push_letter('n');
        e.push_letter('i');
        assert_eq!(top(&e).first(), Some(&"你"));
    }

    #[test]
    fn initials_only() {
        let mut e = engine();
        e.push_letter('z');
        e.push_letter('g');
        let words = top(&e);
        assert!(words.contains(&"中国"), "候选：{words:?}");
    }

    #[test]
    fn partial_last_syllable_keeps_word_first() {
        let mut e = engine();
        for c in "nih".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"你好"));
    }

    /// 末尾音节只剩首字母时也要有满屏候选，不能只出一条词。
    #[test]
    fn trailing_initial_still_fills_the_page() {
        let mut e = Engine::new(PAGE);
        for c in "ranh".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"然后"));
        assert!(
            e.candidates().len() > 1,
            "ranh 应当还有「然」开头的其它组合，实际 {:?}",
            top(&e)
        );
    }

    /// 多音字修正后的常用词要能打出来：`he shi` 的第一候选该是「合适」。
    #[test]
    fn common_word_readings_are_fixed() {
        let mut e = engine();
        for c in "heshi".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"合适"));
    }

    /// 用户点名要能打出来的几个词，`heshi` 的整份候选池里都得有。
    #[test]
    fn he_shi_family_words_are_reachable() {
        let mut e = engine();
        for c in "heshi".chars() {
            e.push_letter(c);
        }
        let mut words = Vec::new();
        for _ in 0..e.page_count() {
            words.extend(e.candidates().iter().map(|c| c.word.clone()));
            e.page_down();
        }
        for want in ["合适", "何时", "何事", "核实"] {
            assert!(
                words.iter().any(|w| w == want),
                "heshi 候选缺 {want}：{words:?}"
            );
        }
    }

    /// 单音节 `shi` 的头一个候选必须是最常见的「是」，而不是别的同音字。
    #[test]
    fn single_syllable_shi_starts_with_shi() {
        let mut e = engine();
        for c in "shi".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"是"));
    }

    #[test]
    fn backspace_rebuilds_candidates() {
        let mut e = engine();
        for c in "nihao".chars() {
            e.push_letter(c);
        }
        assert!(e.backspace());
        assert_eq!(e.buffer(), "niha");
        assert!(!e.candidates().is_empty());
    }

    #[test]
    fn backspace_on_empty_is_not_consumed() {
        let mut e = engine();
        assert!(!e.backspace());
        assert!(!e.composing());
    }

    #[test]
    fn selection_wraps_around() {
        let mut e = engine();
        for c in "ni".chars() {
            e.push_letter(c);
        }
        assert!(e.candidates().len() > 2);
        e.move_selection(1);
        assert_eq!(e.selected(), 1);
        e.move_selection(-1);
        assert_eq!(e.selected(), 0);
        e.move_selection(-1);
        assert_eq!(e.selected(), e.candidates().len() - 1);
    }

    #[test]
    fn take_selected_resets() {
        let mut e = engine();
        for c in "nihao".chars() {
            e.push_letter(c);
        }
        let word = e.take_selected().unwrap();
        assert_eq!(word, "你好");
        assert!(!e.composing());
        assert!(e.candidates().is_empty());
    }

    #[test]
    fn english_mode_passes_through() {
        let mut e = engine();
        e.toggle_mode();
        assert_eq!(e.mode(), Mode::English);
        assert!(!e.push_letter('a'));
    }

    #[test]
    fn buffer_is_bounded() {
        let mut e = engine();
        let mut accepted = 0;
        for _ in 0..64 {
            if e.push_letter('a') {
                accepted += 1;
            }
        }
        assert_eq!(accepted, MAX_BUFFER);
    }

    #[test]
    fn connected_two_chars_compose() {
        let mut e = engine();
        for c in "zheshi".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"这是"));
    }

    #[test]
    fn polyphone_word_matches_both_readings() {
        let mut e = engine();
        for c in "yinhang".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"银行"));
    }

    #[test]
    fn three_syllable_word() {
        let mut e = engine();
        for c in "shurufa".chars() {
            e.push_letter(c);
        }
        assert_eq!(top(&e).first(), Some(&"输入法"));
    }

    #[test]
    fn common_words_rank_first() {
        let cases = [
            ("nihao", "你好"),
            ("women", "我们"),
            ("zhongguo", "中国"),
            ("shurufa", "输入法"),
            ("zheshi", "这是"),
            ("yinhang", "银行"),
            ("xiexie", "谢谢"),
            ("duibuqi", "对不起"),
            ("shenme", "什么"),
            ("weishenme", "为什么"),
            ("zenme", "怎么"),
            ("xianzai", "现在"),
            ("mingtian", "明天"),
            ("pengyou", "朋友"),
            ("gongzuo", "工作"),
        ];
        let mut e = engine();
        let mut bad = Vec::new();
        for (input, expect) in cases {
            e.clear();
            for c in input.chars() {
                e.push_letter(c);
            }
            let got = top(&e).first().cloned();
            if got != Some(expect) {
                bad.push(format!("{input}: 期望 {expect}, 实际 {got:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn typing_latency_is_low() {
        let mut e = engine();
        let inputs = [
            "zheshi", "zhongguo", "shurufa", "women", "nihao", "mingtian", "pengyou",
        ];
        let mut keys = 0;
        let start = std::time::Instant::now();
        for _ in 0..20 {
            for input in inputs {
                e.clear();
                for c in input.chars() {
                    e.push_letter(c);
                    keys += 1;
                }
            }
        }
        let elapsed = start.elapsed();
        let per_key = elapsed / keys;
        println!("{keys} 次按键 {:?}，平均每次 {:?}", elapsed, per_key);
        assert!(per_key.as_micros() < 3000, "每次按键 {per_key:?} 太慢");
    }

    /// 一页最多 `PAGE` 个：候选窗一页就画这么多，翻页才有意义。
    #[test]
    fn page_holds_at_most_one_screen() {
        let mut e = Engine::new(PAGE);
        for c in "shi".chars() {
            e.push_letter(c);
        }
        assert!(
            e.page_count() > 1,
            "shi 的候选应当多到需要翻页，实际 {} 页",
            e.page_count()
        );
        assert!(e.candidates().len() <= PAGE);
    }

    #[test]
    fn page_turns_and_stops_at_ends() {
        let mut e = Engine::new(PAGE);
        for c in "shi".chars() {
            e.push_letter(c);
        }
        let first = e.candidates()[0].word.clone();
        assert_eq!(e.page(), 0);
        e.page_down();
        assert_eq!(e.page(), 1);
        assert_eq!(e.selected(), 0, "翻页后从页首选起");
        assert_ne!(
            e.candidates()[0].word, first,
            "第二页不该和第一页重复"
        );
        // 一直翻下去会停在最后一页，不再绕回。
        for _ in 1..e.page_count() {
            e.page_down();
        }
        assert_eq!(e.page(), e.page_count() - 1);
        e.page_down();
        assert_eq!(e.page(), e.page_count() - 1, "最后一页不再往后翻");
    }

    #[test]
    fn page_up_stays_on_first_page() {
        let mut e = Engine::new(PAGE);
        for c in "shi".chars() {
            e.push_letter(c);
        }
        e.page_up();
        assert_eq!(e.page(), 0, "第一页不再往前翻");
        e.page_down();
        assert_eq!(e.page(), 1);
    }

    #[test]
    fn typing_resets_page() {
        let mut e = Engine::new(PAGE);
        for c in "shi".chars() {
            e.push_letter(c);
        }
        e.page_down();
        e.push_letter('i');
        assert_eq!(e.page(), 0, "继续打字应当回到第一页");
    }

    #[test]
    fn unknown_input_has_no_candidates() {
        let mut e = engine();
        for c in "vvvv".chars() {
            e.push_letter(c);
        }
        assert!(e.candidates().is_empty());
        assert!(e.composing());
    }
}
