//! The core `html` and `xml` templates share, run end to end in both: one
//! program, written once with the label as a blank, checked, compiled,
//! and run with each, and compared with the result written here. A rule
//! of the core that one label changed alone fails here. Each label's own
//! rules are in the corpus: `corpus/features/html_*` and `xml_*`; the
//! parser's half of this test is `skate-html`'s
//! `the_core_is_the_same_in_both_grammars`.

use skate_semantics::Project;
use skate_vm::Limits;

/// The program, with `LABEL` and `MARKUP` for the label and its type.
const CORE: &str = "import @skate.LABEL [MARKUP, LABEL];

constant item = (name: string): MARKUP => LABEL`<li class=\"{name}\">{name}</li>`;

export constant main = (): {
    escaped: MARKUP,
    nested: MARKUP,
    notMarkup: MARKUP,
    absent: MARKUP,
    joined: MARKUP,
    added: MARKUP,
    filled: MARKUP,
    references: MARKUP,
    commented: MARKUP,
    selfClosing: MARKUP,
    shown: string,
} => {
    constant marks = '\"\\'&<> é';
    constant missing: string | null = null;
    constant layout = LABEL`<main><h1>{$title}</h1>{$body}</main>`;
    return {
        escaped: LABEL`<p title=\"{marks}\" lang='{marks}'>{marks}</p>`,
        nested: LABEL`<ul>{item('a')}{[item('b'), item('c')]}</ul>`,
        notMarkup: LABEL`<p>{'<b>x</b>'}</p>`,
        absent: LABEL`<p title=\"{missing}\" class=\"a{missing}b\">{missing}</p>`,
        joined: ['a', 'b'].map(item).join(LABEL`<hr />`),
        added: item('a') + item('b'),
        filled: layout.fill({ title: 'A & B', body: item('c') }),
        references: LABEL`<p title=\"&quot;&#39;\">&amp;&lt;&gt;&apos;&#160;&#xA0;</p>`,
        commented: LABEL`<!-- a comment --><p></p>`,
        selfClosing: LABEL`<svg><path d=\"M0 0\" /></svg>`,
        shown: `{item('<a>')}`,
    };
};
";

/// What both labels give, written by hand.
const EXPECTED: &str = "{ absent: '<p class=\"ab\"></p>', added: '<li class=\"a\">a</li><li class=\"b\">b</li>', commented: '<!-- a comment --><p></p>', escaped: '<p title=\"&#34;&#39;&amp;&lt;&gt; é\" lang=\\'&#34;&#39;&amp;&lt;&gt; é\\'>&#34;&#39;&amp;&lt;&gt; é</p>', filled: '<main><h1>A &amp; B</h1><li class=\"c\">c</li></main>', joined: '<li class=\"a\">a</li><hr /><li class=\"b\">b</li>', nested: '<ul><li class=\"a\">a</li><li class=\"b\">b</li><li class=\"c\">c</li></ul>', notMarkup: '<p>&lt;b&gt;x&lt;/b&gt;</p>', references: '<p title=\"&quot;&#39;\">&amp;&lt;&gt;&apos;&#160;&#xA0;</p>', selfClosing: '<svg><path d=\"M0 0\" /></svg>', shown: '<li class=\"&lt;a&gt;\">&lt;a&gt;</li>' }";

/// Runs `main` of `CORE` written with `label`: its result rendered, or
/// what stopped it.
fn run(label: &str, ty: &str) -> Result<String, String> {
    let index = CORE.replace("LABEL", label).replace("MARKUP", ty);
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("src")).unwrap();
            std::fs::write(
                dir.path().join("skate.toml"),
                format!(
                    "[project]\nskate = '{}'\n",
                    skate_config::read_current_minor()
                ),
            )
            .unwrap();
            std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
            let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
            let loaded = skate_program::load(&project).map_err(|e| e.to_string())?;
            let main = loaded.entry_function("main").expect("main");
            let mut run = loaded.run(Limits::default().enable_checks());
            match run.call(main, Vec::new()) {
                Ok(value) => Ok(run.render(&value)),
                Err(trap) => Err(trap.message),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn the_core_runs_the_same_with_both_labels() {
    assert_eq!(run("html", "Html").as_deref(), Ok(EXPECTED), "html");
    assert_eq!(run("xml", "Xml").as_deref(), Ok(EXPECTED), "xml");
}
