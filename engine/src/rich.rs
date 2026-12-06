//! 글자 요소의 풍부한 표현 — 숫자 올라가는 효과(`count`)와 일부 글자 강조(`spans`)의 순수 함수.
//! 프레임 시각만으로 값이 정해진다(같은 문서 = 같은 프레임).

/// 글자 안에서 찾은 첫 숫자 — `chars[start..end]`가 숫자 글자(천 단위 쉼표·소수점 포함)다.
#[derive(Debug, Clone, PartialEq)]
pub struct NumSpan {
    pub start: usize,
    pub end: usize,
    pub value: f64,
    pub decimals: usize,
    pub comma: bool,
}

/// 첫 숫자(`1,234.56` 꼴)를 찾는다. 앞뒤 기호(`$`·`▲`·`%`)는 숫자가 아니라 그대로 남는다.
pub fn find_number(chars: &[char]) -> Option<NumSpan> {
    let start = chars.iter().position(|c| c.is_ascii_digit())?;
    let mut i = start;
    let mut comma = false;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            i += 1;
        } else if c == ',' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
            comma = true;
            i += 1;
        } else {
            break;
        }
    }
    let mut decimals = 0;
    if chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
        i += 1;
        while chars.get(i).is_some_and(|n| n.is_ascii_digit()) {
            i += 1;
            decimals += 1;
        }
    }
    let text: String = chars[start..i].iter().filter(|c| **c != ',').collect();
    Some(NumSpan { start, end: i, value: text.parse().ok()?, decimals, comma })
}

/// 숫자 `v`를 소수 자릿수·천 단위 쉼표 모양 그대로 적는다.
pub fn format_number(v: f64, decimals: usize, comma: bool) -> String {
    let s = format!("{:.*}", decimals, v);
    if !comma {
        return s;
    }
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (s, None),
    };
    let (sign, digits) = match int.strip_prefix('-') {
        Some(d) => ("-", d.to_string()),
        None => ("", int),
    };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match frac {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

/// 글자 하나마다 정해지는 모양 — 색 덮어쓰기(없으면 `style.color`)와 굵기.
#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub color: Option<String>,
    pub weight: u32,
}

/// `spans` 규칙 하나 — `text`가 값 안에 나타나는 자리(겹치지 않게 앞에서부터 모두)를 칠한다.
pub struct SpanRule<'a> {
    pub text: &'a str,
    pub color: Option<&'a str>,
    pub weight: Option<u32>,
}

/// 글자마다의 모양. 뒤 규칙이 앞 규칙을 덮는다.
pub fn char_attrs(chars: &[char], rules: &[SpanRule], base_weight: u32) -> Vec<Attr> {
    let mut out = vec![Attr { color: None, weight: base_weight }; chars.len()];
    for r in rules {
        let pat: Vec<char> = r.text.chars().collect();
        if pat.is_empty() || pat.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + pat.len() <= chars.len() {
            if chars[i..i + pat.len()] == pat[..] {
                for a in &mut out[i..i + pat.len()] {
                    if let Some(c) = r.color {
                        a.color = Some(c.to_string());
                    }
                    if let Some(w) = r.weight {
                        a.weight = w;
                    }
                }
                i += pat.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

/// 올라가는 숫자를 적용한 화면 글자와 그 글자별 모양. `progress`는 0~1(이미 완화 곡선을 거친 값), `from`은 시작값.
/// 숫자 앞뒤 글자와 그 모양은 그대로, 숫자 자리는 현재 값 글자로 바뀌며 모양은 끝값 첫 글자의 것을 따른다.
pub fn counted(chars: &[char], attrs: &[Attr], num: &NumSpan, from: f64, progress: f32) -> (Vec<char>, Vec<Attr>) {
    let v = from + (num.value - from) * progress.clamp(0.0, 1.0) as f64;
    let shown: Vec<char> = format_number(v, num.decimals, num.comma).chars().collect();
    let mut tc: Vec<char> = chars[..num.start].to_vec();
    let mut ta: Vec<Attr> = attrs[..num.start].to_vec();
    tc.extend(shown.iter());
    ta.extend(std::iter::repeat_n(attrs[num.start].clone(), shown.len()));
    tc.extend_from_slice(&chars[num.end..]);
    ta.extend_from_slice(&attrs[num.end..]);
    (tc, ta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn finds_first_number_with_commas_and_decimals() {
        let n = find_number(&cs("$1,234.56 달러")).unwrap();
        assert_eq!((n.start, n.end, n.decimals, n.comma), (1, 9, 2, true));
        assert!((n.value - 1234.56).abs() < 1e-9);
        let n = find_number(&cs("▲ 3.2%")).unwrap();
        assert_eq!((n.start, n.end, n.decimals, n.comma), (2, 5, 1, false));
        assert!(find_number(&cs("숫자 없음")).is_none());
        // 문장 끝 쉼표·마침표는 숫자에 안 붙는다
        let n = find_number(&cs("총 7,")).unwrap();
        assert_eq!((n.start, n.end), (2, 3));
    }

    #[test]
    fn formats_with_grouping_and_fixed_decimals() {
        assert_eq!(format_number(1234567.891, 2, true), "1,234,567.89");
        assert_eq!(format_number(0.0, 2, true), "0.00");
        assert_eq!(format_number(999.0, 0, true), "999");
        assert_eq!(format_number(1000.0, 0, true), "1,000");
        assert_eq!(format_number(3.26, 1, false), "3.3");
    }

    #[test]
    fn count_keeps_prefix_suffix_and_ends_on_final_text() {
        let text = cs("$1,234.56 상승");
        let attrs = char_attrs(&text, &[], 700);
        let n = find_number(&text).unwrap();
        let (c0, _) = counted(&text, &attrs, &n, 0.0, 0.0);
        assert_eq!(c0.iter().collect::<String>(), "$0.00 상승");
        let (c1, a1) = counted(&text, &attrs, &n, 0.0, 1.0);
        assert_eq!(c1.iter().collect::<String>(), "$1,234.56 상승");
        assert_eq!(c1.len(), a1.len());
        let (c, _) = counted(&text, &attrs, &n, 0.0, 0.5);
        assert_eq!(c.iter().collect::<String>(), "$617.28 상승");
    }

    #[test]
    fn spans_color_every_occurrence_and_later_rules_win() {
        let text = cs("3.2% 올라 3.2% 마감");
        let rules = [
            SpanRule { text: "3.2%", color: Some("#ff9f1c"), weight: Some(900) },
            SpanRule { text: "마감", color: Some("#00ff00"), weight: None },
        ];
        let a = char_attrs(&text, &rules, 400);
        assert_eq!(a[0].color.as_deref(), Some("#ff9f1c"));
        assert_eq!(a[0].weight, 900);
        assert_eq!(a[4].color, None);
        assert_eq!(a[4].weight, 400);
        assert_eq!(a[8].color.as_deref(), Some("#ff9f1c"));
        assert_eq!(a[13].color.as_deref(), Some("#00ff00"));
        assert_eq!(a[13].weight, 400);
    }
}
