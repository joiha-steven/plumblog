//! Newest-first ordering for the few posts the 404 page suggests.

/// Orders `items` newest first by `at`. A selection sort on purpose: the list holds about ten
/// posts, and `slice::sort_by_key` on a post type added 1,437 B gzip to the deployed wasm
/// (measured on #608), its own generic sort instance for one call site.
pub fn newest_first<T>(items: &mut [T], at: impl Fn(&T) -> i64) {
    for i in 0..items.len() {
        let pick = (i..items.len()).fold(i, |best, j| {
            if at(&items[j]) > at(&items[best]) {
                j
            } else {
                best
            }
        });
        items.swap(i, pick);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn orders_newest_first() {
        let mut v = [(1, 'a'), (5, 'b'), (3, 'c'), (5, 'd')];
        super::newest_first(&mut v, |p| p.0);
        assert_eq!(v, [(5, 'b'), (5, 'd'), (3, 'c'), (1, 'a')]);
    }
}
