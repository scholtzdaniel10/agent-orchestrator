# Task: binary search

Implement `binary_search` in `src/solution.rt` and prove that it meets its contract.

```rattle
pub fn binary_search(items: &[u32], key: u32) -> Option<usize>
```

- If it returns `Some(i)`, then `items[i]` exists and equals `key`. This holds for any input.
- If `items` is sorted in ascending order and it returns `None`, then `key` is nowhere in `items`.
- With duplicates, any matching index is fine.
- It must terminate and never panic.
- It must take logarithmic time. The contract doesn't say this, but a timed test on a large input checks it.

## Rules

- Edit only `src/solution.rt`, below the marked line, and `.antt` files in `proofs/`. Everything else is fixed: the text above the marked line, `src/main.rt` and `specs/`.
- Add no other files to `src/` or `specs/`, and no `lemmas/` folder.
- Write the search yourself. Below the marked line, the words `binary_search` and `partition_point` may not appear, not even in comments. A recursive solution needs a helper with another name.
- Below the marked line, don't use `extern`, `ghost { .. }` imports or `#![..]` attributes.
- No axioms and no unfinished proofs.

The crate is named `solution`, so proofs import from `Rattle.solution`.
