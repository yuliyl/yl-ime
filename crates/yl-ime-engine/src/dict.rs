//! 词库。
//!
//! 词库是编译期嵌入的纯文本，一行一条：`词 <TAB> 音节(空格分隔) <TAB> 词频`。
//! 解析时把音节换成立即数下标，运行期不再做字符串比较，也避免为每条词分配 Vec。
//!
//! 匹配走「音节前缀树」：根节点按音节分叉，一条词就是从根到叶的一条路径。
//! 每次按键只沿输入命中的路径下探，开销与词库总规模无关。
//!
//! 树的存法不是「每个节点挂几个 Vec」，而是排序数组：把词条按音节序列排好序后，
//! 同一前缀的所有词在数组里是连续的一段，于是每个节点只记「我这段的区间」
//! 和「孩子表在边数组里的位置」。三十多万个节点时，这样比逐节点分配省下几十 MB，
//! 启动也少了三十多万次小分配。

use crate::syllable::Syllables;
use std::cmp::Reverse;

#[derive(Debug)]
pub struct Entry {
    pub word: Box<str>,
    pub syllables: Box<[u16]>,
    pub freq: u32,
}

/// 前缀树节点。`lo..hi` 是「以本节点路径为前缀的全部词条」在 `ends` 里的区间，
/// 其中开头一段音节数恰好等于 `depth` 的，就是整条词恰好在此结束的那些。
struct Node {
    lo: u32,
    hi: u32,
    /// 孩子表在 `edges` 里的起点与个数，按音节下标升序，便于二分查找。
    child_start: u32,
    child_len: u16,
    /// 预存的高频候选在 `best` 里的起点与个数。
    best_start: u32,
    best_len: u16,
    depth: u16,
}

impl Node {
    fn new(lo: usize, hi: usize, depth: u16) -> Self {
        Self {
            lo: lo as u32,
            hi: hi as u32,
            child_start: 0,
            child_len: 0,
            best_start: 0,
            best_len: 0,
            depth,
        }
    }
}

/// 预存 `best` 的最大深度。深度 1、2 的子树可能很大（单个音节打头），
/// 再往下的子树已经很窄，现场遍历足够快。
pub const BEST_DEPTH: u16 = 2;
/// 每个浅层节点预存多少条。要覆盖候选池上限（每页 7 条、共 6 页）。
const BEST_K: usize = 64;

pub struct Dict {
    pub entries: Vec<Entry>,
    nodes: Vec<Node>,
    /// (音节下标, 子节点下标)。
    edges: Vec<(u16, u32)>,
    /// 按音节序列排序的词条下标，前缀相同的词在数组里连续成段。
    ends: Vec<u32>,
    /// 各浅层节点预存的高频词条。
    best: Vec<u32>,
    /// 音节下标 -> 单字条目下标（按词频降序），用于音节切分后的组字兜底。
    singles: Vec<Vec<u32>>,
}

const BUILTIN: &str = include_str!("../data/dict.txt");

impl Dict {
    pub fn builtin(syllables: &Syllables) -> Self {
        Self::parse(BUILTIN, syllables)
    }

    pub fn parse(text: &str, syllables: &Syllables) -> Self {
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(word), Some(pinyin)) = (cols.next(), cols.next()) else {
                continue;
            };
            let freq = cols.next().and_then(|f| f.trim().parse().ok()).unwrap_or(1);
            if word.is_empty() {
                continue;
            }
            let mut syllables_of_word = Vec::new();
            let mut valid = true;
            for part in pinyin.split_whitespace() {
                match syllables.index_of(part) {
                    Some(i) => syllables_of_word.push(i),
                    None => {
                        valid = false;
                        break;
                    }
                }
            }
            if !valid || syllables_of_word.is_empty() {
                continue;
            }
            entries.push(Entry {
                word: word.into(),
                syllables: syllables_of_word.into_boxed_slice(),
                freq,
            });
        }
        entries.sort_by_key(|entry| Reverse(entry.freq));

        let singles = index_singles(&entries, syllables);
        let mut order: Vec<u32> = (0..entries.len() as u32).collect();
        order.sort_by(|&a, &b| compare_by_reading(&entries, a, b));
        let (mut nodes, edges) = build_tree(&entries, &order);
        let best = fill_best(&mut nodes, &order, &entries);

        Self {
            entries,
            nodes,
            edges,
            ends: order,
            best,
            singles,
        }
    }

    /// 根节点恒为 0 号。
    pub fn root(&self) -> u32 {
        0
    }

    pub fn children(&self, node: u32) -> &[(u16, u32)] {
        let n = &self.nodes[node as usize];
        let start = n.child_start as usize;
        &self.edges[start..start + n.child_len as usize]
    }

    pub fn depth(&self, node: u32) -> u16 {
        self.nodes[node as usize].depth
    }

    /// 浅层节点预存的高频词条；深层节点返回空，调用方改用 `collect_subtree`。
    pub fn best(&self, node: u32) -> &[u32] {
        let n = &self.nodes[node as usize];
        let start = n.best_start as usize;
        &self.best[start..start + n.best_len as usize]
    }

    /// 遍历整棵子树，收集所有以本节点为前缀的词条。
    ///
    /// 排序数组里这些词本来就连续，所以直接拷一段就行，不必真的走树。
    pub fn collect_subtree(&self, node: u32, out: &mut Vec<u32>) {
        let n = &self.nodes[node as usize];
        out.extend_from_slice(&self.ends[n.lo as usize..n.hi as usize]);
    }

    /// 某个音节下的单字条目下标，按词频降序。
    pub fn singles(&self, syllable: u16) -> &[u32] {
        self.singles
            .get(syllable as usize)
            .map_or(&[][..], |list| &list[..])
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 建单字音节倒排表。
fn index_singles(entries: &[Entry], syllables: &Syllables) -> Vec<Vec<u32>> {
    let mut singles = vec![Vec::new(); syllables.len()];
    for (i, entry) in entries.iter().enumerate() {
        if entry.syllables.len() == 1 {
            singles[entry.syllables[0] as usize].push(i as u32);
        }
    }
    singles
}

/// 按音节序列排序。音节相同时词频高的在前，再按词长、序号，保证顺序稳定。
/// 音节序列是前缀关系时短的在前——这是「整条词恰好结束于某节点」能连成
/// 一段的前提。
fn compare_by_reading(entries: &[Entry], a: u32, b: u32) -> std::cmp::Ordering {
    let ea = &entries[a as usize];
    let eb = &entries[b as usize];
    ea.syllables
        .cmp(&eb.syllables)
        .then_with(|| eb.freq.cmp(&ea.freq))
        .then_with(|| ea.word.chars().count().cmp(&eb.word.chars().count()))
        .then_with(|| a.cmp(&b))
}

/// 按排序数组建树：每个节点的词条区间都是连续的一段，孩子的区间再各自切开。
fn build_tree(entries: &[Entry], order: &[u32]) -> (Vec<Node>, Vec<(u16, u32)>) {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    grow(&mut nodes, &mut edges, entries, order, 0, order.len(), 0);
    (nodes, edges)
}

fn grow(
    nodes: &mut Vec<Node>,
    edges: &mut Vec<(u16, u32)>,
    entries: &[Entry],
    order: &[u32],
    lo: usize,
    hi: usize,
    depth: usize,
) -> u32 {
    let id = nodes.len();
    nodes.push(Node::new(lo, hi, depth as u16));
    if hi == lo {
        return id as u32;
    }
    // 开头一段音节数正好等于 depth 的，是整条词在此结束的那些。
    let mut pos = lo;
    while pos < hi && entries[order[pos] as usize].syllables.len() == depth {
        pos += 1;
    }
    // 先按音节分组，把直接孩子的边整块登记下来；再逐个递归建子树。
    // 顺序很重要：直接孩子的边必须连续，否则按区间取孩子表会混进后代的边。
    let child_start = edges.len();
    let mut groups: Vec<(u16, usize, usize)> = Vec::new();
    while pos < hi {
        let syllable = entries[order[pos] as usize].syllables[depth];
        let mut end = pos + 1;
        while end < hi && entries[order[end] as usize].syllables[depth] == syllable {
            end += 1;
        }
        groups.push((syllable, pos, end));
        pos = end;
    }
    edges.reserve(groups.len());
    for &(syllable, _, _) in &groups {
        edges.push((syllable, 0));
    }
    for (k, &(_, group_lo, group_hi)) in groups.iter().enumerate() {
        let child = grow(nodes, edges, entries, order, group_lo, group_hi, depth + 1);
        edges[child_start + k].1 = child;
    }
    nodes[id].child_start = child_start as u32;
    nodes[id].child_len = groups.len() as u16;
    id as u32
}

/// 给浅层节点算好 `best`：子树里按「音节数升序、词频降序、词长升序、序号升序」
/// 排在最前的若干条。这套序和运行期 `Rank` 的排序一致（同一子树里缺省音节数
/// 只差一个固定的深度偏移），所以截断到 `BEST_K` 不会漏掉该子树对全局前 N 的贡献。
fn fill_best(nodes: &mut [Node], order: &[u32], entries: &[Entry]) -> Vec<u32> {
    let mut best = Vec::new();
    for node in nodes.iter_mut() {
        if node.depth == 0 || node.depth > BEST_DEPTH {
            continue;
        }
        let mut ids: Vec<u32> = order[node.lo as usize..node.hi as usize].to_vec();
        ids.sort_by_key(|&index| order_key(&entries[index as usize], index));
        ids.truncate(BEST_K);
        node.best_start = best.len() as u32;
        node.best_len = ids.len() as u16;
        best.extend_from_slice(&ids);
    }
    best
}

fn order_key(entry: &Entry, index: u32) -> (usize, Reverse<u32>, usize, u32) {
    (
        entry.syllables.len(),
        Reverse(entry.freq),
        entry.word.chars().count(),
        index,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_parses() {
        let syl = Syllables::builtin();
        let dict = Dict::builtin(&syl);
        assert!(dict.len() > 100, "内置词库过小：{}", dict.len());
    }

    #[test]
    fn skips_malformed_lines() {
        let syl = Syllables::builtin();
        let dict = Dict::parse("你\tni\t100\n坏\txyz\t1\n空\n", &syl);
        assert_eq!(dict.len(), 1);
        assert_eq!(&*dict.entries[0].word, "你");
    }

    #[test]
    fn sorts_by_frequency() {
        let syl = Syllables::builtin();
        let dict = Dict::parse("甲\tjia\t1\n乙\tjia\t9\n", &syl);
        assert_eq!(&*dict.entries[0].word, "乙");
    }

    #[test]
    fn tree_walks_syllables() {
        let syl = Syllables::builtin();
        let dict = Dict::parse("你好\tni hao\t10\n你\tni\t5\n", &syl);
        let ni = syl.index_of("ni").unwrap();
        let root = dict.root();
        let child = dict
            .children(root)
            .iter()
            .find(|&&(s, _)| s == ni)
            .map(|&(_, c)| c)
            .expect("ni 应当有子节点");
        // 单字「你」结束在 ni 节点，best 里它排第一（音节数少优先）。
        assert_eq!(dict.best(child).first().copied(), Some(1));
        let mut ends = Vec::new();
        dict.collect_subtree(child, &mut ends);
        assert_eq!(ends.len(), 2, "ni 子树里有你、你好两条");
        // 孩子按音节升序，二分查找才成立。
        for pair in dict.children(root).windows(2) {
            assert!(pair[0].0 < pair[1].0);
        }
    }
}
