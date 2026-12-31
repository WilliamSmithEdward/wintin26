use wintin_core::glob::{glob_match, is_abrev};
use wintin_core::list::{ListMode, TinList};
use wintin_core::parser_args::{
    expand_speedwalk, full_dir, get_arg_all, get_arg_in_braces, get_arg_stop_spaces,
    get_arg_with_spaces, is_speedwalk_dirs, prepare_for_write, prepare_quotes,
};

#[test]
fn glob_match_basic_and_escaped() {
    assert!(glob_match("hello", "hello"));
    assert!(!glob_match("hello", "hell"));
    assert!(glob_match("*", ""));
    assert!(glob_match("*", "anything at all"));
    assert!(glob_match("a*b*c", "axxxbyyyc"));
    assert!(glob_match("a*b*c", "abc"));
    assert!(!glob_match("a*b*c", "ab"));
    assert!(glob_match(r"foo\*bar", "foo*bar"));
    assert!(!glob_match(r"foo\*bar", "fooxxxbar"));
    assert!(glob_match(r"a\\b", r"a\b"));
    assert!(glob_match(r"end\", r"end\"));
    assert!(!glob_match(r"end\", "end"));
}

#[test]
fn glob_match_pathological_no_hang() {
    // Classic exponential-backtracking input for naive recursive glob matchers.
    let pat = "*a*a*a*a*a*a*a*a*a*a*a*a*a*a*b";
    let txt = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    assert!(!glob_match(pat, txt));
}

#[test]
fn is_abrev_semantics() {
    assert!(is_abrev("ac", "action"));
    assert!(is_abrev("action", "action"));
    assert!(!is_abrev("actions", "action"));
    assert!(!is_abrev("", "action"));
}

#[test]
fn tinlist_alpha_and_priority_ordering() {
    let mut alpha = TinList::new();
    alpha.insert("zeta", "1", "0", ListMode::Alpha);
    alpha.insert("alpha", "2", "0", ListMode::Alpha);
    alpha.insert("mid", "3", "0", ListMode::Alpha);
    let keys: Vec<&str> = alpha.iter().map(|n| n.left.as_str()).collect();
    assert_eq!(keys, vec!["alpha", "mid", "zeta"]);

    let mut prio = TinList::new();
    prio.insert("low", "a", "9", ListMode::Priority);
    prio.insert("high_b", "b", "1", ListMode::Priority);
    prio.insert("high_a", "c", "1", ListMode::Priority);
    prio.insert("default", "d", "5", ListMode::Priority);
    let order: Vec<(&str, &str)> = prio
        .iter()
        .map(|n| (n.pr.as_str(), n.left.as_str()))
        .collect();
    assert_eq!(
        order,
        vec![("1", "high_a"), ("1", "high_b"), ("5", "default"), ("9", "low")]
    );
}

#[test]
fn tinlist_search_begin_and_wild() {
    let mut list = TinList::new();
    list.insert("k", "kill %0", "0", ListMode::Alpha);
    list.insert("kill", "kill %0", "0", ListMode::Alpha);
    list.insert("kick target", "kick", "0", ListMode::Alpha);

    assert_eq!(
        list.search_begin("k", ListMode::Alpha).map(|n| n.left.as_str()),
        Some("k")
    );
    assert_eq!(
        list.search_begin("kick", ListMode::Alpha).map(|n| n.left.as_str()),
        Some("kick target")
    );
    assert!(list.search_begin("ki", ListMode::Alpha).is_none());

    let wild: Vec<&str> = list.search_wild("k*").into_iter().map(|n| n.left.as_str()).collect();
    assert_eq!(wild, vec!["k", "kick target", "kill"]);

    let removed = list.delete_wild("ki*");
    assert_eq!(removed.len(), 2);
    assert_eq!(list.len(), 1);
}

#[test]
fn parser_argument_helpers() {
    assert_eq!(get_arg_stop_spaces("  hello world;next"), ("hello".into(), " world;next"));
    assert_eq!(
        get_arg_stop_spaces(r#"  "hello;world" tail"#),
        ("hello;world".into(), " tail")
    );
    assert_eq!(
        get_arg_all("a {b;c} d;rest"),
        ("a {b;c} d".into(), ";rest")
    );
    assert_eq!(
        get_arg_with_spaces(r"hello \; world;next"),
        ("hello ; world".into(), ";next")
    );

    let (arg, rest, unmatched) = get_arg_in_braces(" {outer {inner} end} tail", false);
    assert!(!unmatched);
    assert_eq!(arg, "outer {inner} end");
    assert_eq!(rest, " tail");

    let (arg2, rest2, unmatched2) = get_arg_in_braces("{missing close", true);
    assert!(unmatched2);
    assert_eq!(arg2, "missing close");
    assert_eq!(rest2, "");
}

#[test]
fn speedwalk_parsing_and_trailing_digit_bug_fix() {
    assert!(is_speedwalk_dirs("3n2eu"));
    assert!(is_speedwalk_dirs("n"));
    assert!(!is_speedwalk_dirs("123"));
    assert!(!is_speedwalk_dirs("north"));
    assert_eq!(expand_speedwalk("3n2eu"), vec!['n', 'n', 'n', 'e', 'e', 'u']);
    // Regression from PARSE.C comment: trailing digit ("u7") must not panic or go out of bounds.
    assert_eq!(expand_speedwalk("u7"), vec!['u']);
    assert_eq!(full_dir('n'), Some("north"));
    assert_eq!(full_dir('z'), None);
}

#[test]
fn write_formatting_and_quotes() {
    assert_eq!(
        prepare_for_write('#', "action", "foo", "bar", "3"),
        "#action {foo} {bar} {3}\n"
    );
    assert_eq!(
        prepare_for_write('/', "alias", "k", "kill", ""),
        "/alias {k} {kill}\n"
    );
    assert_eq!(
        prepare_quotes(r#"say "hi" {keep "raw"}"#),
        r#"say \"hi\" {keep "raw"}"#
    );
}
