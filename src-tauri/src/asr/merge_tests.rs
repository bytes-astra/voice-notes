//! `asr` 模块的单元测试（从 `asr.rs` 拆出）。

use super::*;

#[test]
fn merges_overlapping_text() {
    let texts = vec![
        "今天下午三点我们开一个产品评审会讨论下个版本的排期和优先级主要是把核心流程的体验做顺再把一些边角".to_string(),
        "版本的排期和优先级主要是把核心流程的体验做顺再把一些边角的功能砍掉这样团队能专注".to_string(),
    ];
    let merged = merge_transcripts(&texts);
    println!("合并结果：{merged}");
    assert!(
        merged.contains("一些边角的功能砍掉"),
        "边界处被劈开了: {merged}"
    );
    assert_eq!(merged.matches("边角").count(), 1, "边界处重复了: {merged}");
}

#[test]
fn keeps_text_when_no_overlap() {
    let texts = vec!["第一句话。".to_string(), "完全不相干的内容。".to_string()];
    let merged = merge_transcripts(&texts);
    assert_eq!(merged, "第一句话。完全不相干的内容。");
}

#[test]
fn ignores_punctuation_when_comparing() {
    // 前一段以句号结尾，后一段开头没有句号 —— 也要能对上
    let texts = vec![
        "排期和优先级。".to_string(),
        "排期和优先级主要是".to_string(),
    ];
    let merged = merge_transcripts(&texts);
    assert_eq!(merged, "排期和优先级。主要是");
}

#[test]
fn short_common_part_is_not_merged() {
    // 只对上 2 个字（不足 MIN_OVERLAP_CHARS），宁可保留重复也不删
    let texts = vec!["好的".to_string(), "好的继续".to_string()];
    let merged = merge_transcripts(&texts);
    assert_eq!(merged, "好的好的继续");
}

/// 重叠比较时忽略的标点：ASCII 与常用全角标点都要认，汉字 / 字母 / emoji 不算。
#[test]
fn merge_punctuation_covers_ascii_and_fullwidth_punctuation() {
    for ch in ['.', ',', '!', '?', ';', ':', '(', ')'] {
        assert!(is_merge_punct(ch), "ASCII 标点 {ch:?} 该被忽略");
    }
    for ch in ['。', '！', '？', '、', '；', '：', '（', '）', '《', '》'] {
        assert!(is_merge_punct(ch), "全角标点 {ch:?} 该被忽略");
    }
    for ch in ['你', '好', 'a', '1', '😀'] {
        assert!(!is_merge_punct(ch), "{ch:?} 不是标点，不能被忽略");
    }
}

/// 对不上就不切（返回 0，保留整段 next）。
#[test]
fn overlap_cut_returns_zero_without_overlap() {
    assert_eq!(overlap_cut("你好世界", "再见"), 0);
}

/// 重叠区里有 ASCII 标点时照样能对上，切点落在 next 的字符边界上。
#[test]
fn overlap_cut_ignores_ascii_punctuation() {
    let next = "世界今天。再见";
    let cut = overlap_cut("你好世界今天", next);
    assert_eq!(cut, "世界今天。".len(), "切点应在「再见」之前");
    assert_eq!(&next[cut..], "再见");
}

/// 重叠区里的全角标点同样忽略，返回的是原始字符串里的字节位置。
#[test]
fn overlap_cut_ignores_fullwidth_punctuation() {
    let next = "一起出发《再见》";
    let cut = overlap_cut("我们《一起出发》", next);
    assert_eq!(cut, "一起出发《".len(), "切点应在《之后");
    assert_eq!(&next[cut..], "再见》");
}

/// emoji 是多字节字符：字节映射必须按原始字符串的位置算，不能按字符数当字节数。
#[test]
fn overlap_cut_maps_emoji_to_the_right_byte_offset() {
    let next = "你好世界😀再";
    let cut = overlap_cut("a😀你好世界", next);
    assert_eq!(cut, "你好世界".len());
    assert_eq!(&next[cut..], "😀再");
}

/// 至少要对上 4 个非标点字符才切；恰好 4 个能切，3 个不切。
#[test]
fn overlap_cut_requires_at_least_four_matching_chars() {
    let next = "一二三四五";
    let cut = overlap_cut("一二三四", next);
    assert_eq!(cut, "一二三四".len(), "恰好 4 个字应该切");
    assert_eq!(&next[cut..], "五");

    assert_eq!(
        overlap_cut("一二三", next),
        0,
        "只对上 3 个字（不足 MIN_OVERLAP_CHARS）宁可保留重复也不切"
    );
}

/// 重叠覆盖整个 next 时返回 next.len()（`next_bytes.get(n)` 的越界分支）。
#[test]
fn overlap_cut_handles_overlap_covering_the_whole_next_text() {
    let next = "二三四五";
    let cut = overlap_cut("一二三四五", next);
    assert_eq!(cut, next.len());
    assert!(next[cut..].is_empty());
}

/// 重叠长度封顶在 MAX_OVERLAP_CHARS：超长重复只切掉上限那么多。
#[test]
fn overlap_cut_caps_the_overlap_length() {
    let previous = "a".repeat(250);
    let next = format!("{}b", "a".repeat(250));
    let cut = overlap_cut(&previous, &next);
    assert_eq!(cut, MAX_OVERLAP_CHARS);
    assert_eq!(next[cut..], format!("{}b", "a".repeat(50)));
}
