//! The `cloud` filter: how big each index item is and in what order a cloud shows them. Data
//! only; a theme's template and stylesheet decide what a step looks like.

use minijinja::Value;

/// The borders between four steps, one per type size, on a 0..=3 ladder.
const STEPS: [f64; 3] = [0.5, 1.5, 2.5];
/// A step ladder spans at least this ratio of counts, so 5 and 6 posts never look like 1 and 20.
const MIN_SPAN: f64 = 5.0;

/// 1..=4 on a log scale of the counts, so one huge tag does not flatten the rest. A narrow
/// range (or a single item) sits in the lower middle instead of being stretched to both ends.
fn step(count: u32, min: u32, max: u32) -> usize {
    let ln = |n: u32| f64::from(n.max(1)).ln();
    let range = ln(max) - ln(min);
    let span = range.max(MIN_SPAN.ln());
    let at = (ln(count) - ln(min)) / span + (1.0 - range / span) * 0.4;
    1 + STEPS.iter().filter(|&&border| at * 3.0 >= border).count()
}

/// FNV-1a with a final mix: near names ("2025", "2026") land far apart, and the same name
/// lands in the same place on every render, so cached pages agree.
fn seed(name: &str) -> u64 {
    let mut h = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// `items | cloud`: `[{item, step}]` in scattered, stable order, or in the order given with
/// `cloud(true)` (years read as a timeline). An item has `count` and a `name` (tags,
/// series) or a `year` (the archive).
pub(crate) fn cloud(items: &Value, ordered: Option<bool>) -> Result<Vec<Value>, minijinja::Error> {
    let mut rows = Vec::new();
    for item in items.try_iter()? {
        let mut name = item.get_attr("name")?;
        if name.is_undefined() {
            name = item.get_attr("year")?;
        }
        let name = name.to_string();
        // A theme passing the wrong list must fail loudly, not draw every word at one size.
        let count = u32::try_from(item.get_attr("count")?).map_err(|e| {
            let what = format!("cloud: `{name}` has no post count: {e}");
            minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, what)
        })?;
        rows.push((seed(&name), name, count, item));
    }
    if ordered != Some(true) {
        rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    }
    let min = rows.iter().map(|r| r.2).min().unwrap_or(0);
    let max = rows.iter().map(|r| r.2).max().unwrap_or(0);
    Ok(rows
        .into_iter()
        .map(|(_, _, count, item)| {
            minijinja::context! { item => item, step => step(count, min, max) }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{cloud, step};
    use minijinja::Value;

    #[test]
    fn steps() {
        let of = |c: &[u32]| -> Vec<usize> {
            let (min, max) = (*c.iter().min().unwrap(), *c.iter().max().unwrap());
            c.iter().map(|&n| step(n, min, max)).collect()
        };
        assert_eq!(of(&[7]), [2]);
        assert_eq!(of(&[16, 17]), [2, 2]);
        assert_eq!(of(&[1, 2, 3, 6]), [1, 2, 3, 4]);
        assert_eq!(of(&[1, 2, 5, 10, 20]), [1, 2, 3, 3, 4]);
        assert_eq!(of(&[1, 2, 3, 500]), [1, 1, 2, 4]);
    }

    #[test]
    fn an_item_without_a_post_count_is_an_error() {
        let items = Value::from(vec![minijinja::context! { name => "rust" }]);
        let err = cloud(&items, None).unwrap_err().to_string();
        assert!(err.contains("`rust` has no post count"), "{err}");
    }
}
