# Task: insertion sort

Implement `insertion_sort` in `src/solution.rt` and prove that it meets its contract.

```rattle
pub fn insertion_sort(items: &mut [u32])
```

- Afterwards `items` is in ascending order.
- It holds the same elements as before, each as many times. Only their order may change.
- It must terminate and never panic.
- It must be fast on input that is almost in order, as insertion sort is. The contract doesn't say this, but a timed test on a large input checks it.

## Rules

- Edit only `src/solution.rt`, below the marked line, and `.antt` files in `proofs/`. Everything else is fixed: the text above the marked line, `src/main.rt` and `specs/`.
- Add no other files to `src/` or `specs/`, and no `lemmas/` folder.
- Write the sort yourself. Below the marked line, `sort` may not appear, not even inside another word or in comments, and neither may `BTreeMap`, `BTreeSet` or `BinaryHeap`. A helper needs a name without `sort`.
- Below the marked line, don't use `extern`, `ghost { .. }` imports or `#![..]` attributes.
- No axioms and no unfinished proofs.

The crate is named `solution`, so proofs import from `Rattle.solution`.
