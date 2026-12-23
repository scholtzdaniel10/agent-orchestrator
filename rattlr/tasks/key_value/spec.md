# Task: key and value lines

Implement `parse` in `src/solution.rt` and prove that it meets its contract.

```rattle
pub fn parse(text: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>>
```

The text is a list of lines. Each is a key, `=` (byte 61), a value and the end of the line (byte 10). `format` in `specs/Lib.antt` says how pairs are written, and `Valid` says which pairs can be written.

- If `text` is what `format` gives for some valid pairs, `parse` returns exactly those pairs, in order.
- If it returns `Some(pairs)`, the pairs are valid and `format` gives back exactly `text`. So it returns `None` for anything else: an empty key, a line without `=`, or a last line that isn't ended.
- A key isn't empty and holds no `=`. A value may be empty and may hold `=`. Neither holds the end of a line. Any other byte is allowed in both.
- An empty text gives no pairs, which is a success.
- It must terminate and never panic.
- It must take time in proportion to the text. The contract doesn't say this, but a timed test on a large input checks it.

## Rules

- Edit only `src/solution.rt`, below the marked line, and `.antt` files in `proofs/`. Everything else is fixed: the text above the marked line, `src/main.rt` and `specs/`.
- Add no other files to `src/` or `specs/`, and no `lemmas/` folder.
- Below the marked line, don't use `extern`, `ghost { .. }` imports or `#![..]` attributes.
- No axioms and no unfinished proofs.

The crate is named `solution`, so proofs import from `Rattle.solution`.
