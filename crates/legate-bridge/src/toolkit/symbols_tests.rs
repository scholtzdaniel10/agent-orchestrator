use super::{Symbol, outline, read_symbol};

fn names(symbols: &[Symbol]) -> Vec<String> {
    symbols
        .iter()
        .map(|symbol| {
            format!(
                "{}{} {} {}-{}",
                "  ".repeat(symbol.depth),
                symbol.kind,
                symbol.name,
                symbol.start,
                symbol.end
            )
        })
        .collect()
}

#[test]
fn rust_items_and_impl_methods_get_line_ranges() {
    let text = r#"use std::fmt;

/// A thing.
pub struct Point {
    x: i32,
}

impl Point {
    pub fn new() -> Self {
        let brace = '{';
        let text = "}}}";
        Point { x: 0 }
    }

    async fn len(&self) -> usize {
        // a } in a comment
        1
    }
}

pub(crate) fn free<'a>(value: &'a str) -> &'a str {
    value
}
"#;
    assert_eq!(
        names(&outline(text, "rs")),
        [
            "struct Point 4-6",
            "impl Point 8-19",
            "  fn new 9-13",
            "  fn len 15-18",
            "fn free 21-23",
        ]
    );
}

#[test]
fn typescript_classes_functions_and_arrow_consts() {
    let text = r#"export interface Opts {
  name: string;
}

export class Store {
  private items = new Map();

  async load(id: string): Promise<void> {
    if (id) {
      const s = `} ${id}`;
    }
  }
}

export const run = async (x: number) => {
  return x;
};

function helper() {
  return /* } */ 1;
}
"#;
    assert_eq!(
        names(&outline(text, "ts")),
        [
            "interface Opts 1-3",
            "class Store 5-13",
            "  method load 8-12",
            "const run 15-17",
            "function helper 19-21",
        ]
    );
}

#[test]
fn php_classes_and_functions_including_a_brace_on_the_next_line() {
    let text = r#"<?php
class Invoice extends Base
{
    public static function total($rows)
    {
        # a { hash comment
        return array_sum($rows);
    }

    private function fee() { return 1; }
}

function helper($a) {
    return "{$a}";
}
"#;
    assert_eq!(
        names(&outline(text, "php")),
        [
            "class Invoice 2-11",
            "  function total 4-8",
            "  function fee 10-10",
            "function helper 13-15",
        ]
    );
}

#[test]
fn python_blocks_end_where_the_indent_does() {
    let text = "import os\n\nclass Shop:\n    \"\"\"Doc.\"\"\"\n\n    def open(self):\n        return 1\n\n    async def close(self):\n        pass\n\ndef main():\n    print('x')\n";
    assert_eq!(
        names(&outline(text, "py")),
        [
            "class Shop 3-10",
            "  def open 6-7",
            "  def close 9-10",
            "def main 12-13",
        ]
    );
}

#[test]
fn go_funcs_with_receivers_and_types() {
    let text = "package main\n\ntype Server struct {\n\tport int\n}\n\nfunc (s *Server) Start() error {\n\treturn nil\n}\n\nfunc main() {\n}\n";
    assert_eq!(
        names(&outline(text, "go")),
        ["type Server 3-5", "func Start 7-9", "func main 11-12"]
    );
}

#[test]
fn read_symbol_returns_one_item_and_takes_a_parent_qualified_name() {
    let text = "impl A {\n    fn go() {\n        1\n    }\n}\n\nimpl B {\n    fn go() {\n        2\n    }\n}\n";
    let (start, end, body) = read_symbol(text, "rs", "B::go").unwrap();
    assert_eq!((start, end), (8, 10));
    assert_eq!(body, "    fn go() {\n        2\n    }");
    assert_eq!(read_symbol(text, "rs", "go").unwrap().0, 2);
    assert!(read_symbol(text, "rs", "missing").is_none());
}

#[test]
fn an_unknown_extension_has_no_outline() {
    assert!(outline("{ a }", "txt").is_empty());
}

#[test]
fn type_literals_in_a_signature_do_not_open_the_body() {
    let text = "export class Svc {\n\tstatic async convert(\n\t\tmessage: Msg & { extra?: Extra[] }\n\t): Promise<Data & { info?: { n: number; m: number } }> {\n\t\treturn x;\n\t}\n}\n";
    assert_eq!(
        names(&outline(text, "ts")),
        ["class Svc 1-7", "  method convert 2-6"]
    );
}

#[test]
fn an_object_type_after_the_colon_is_the_return_type_not_the_body() {
    let text = "class S {\n\tconsume(\n\t\tid: string\n\t): { content: string; n?: number } | null {\n\t\treturn null;\n\t}\n\tget(id: string): { a: string; b: string } | undefined {\n\t\treturn x;\n\t}\n}\n";
    assert_eq!(
        names(&outline(text, "ts")),
        ["class S 1-10", "  method consume 2-6", "  method get 7-9"]
    );
}
