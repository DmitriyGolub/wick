use super::*;

fn markdown(html: &str) -> String {
    convert(html, "https://example.com/docs/page.html").markdown
}

#[test]
fn keeps_headings_paragraphs_and_inline_marks() {
    let html = "<html><head><title> My  Page </title><style>p{}</style></head><body>\
        <h1>Title</h1><p>Some <b>bold</b> and <em>soft</em> text with <code>x = 1</code>.</p>\
        <p>Second&nbsp;line<br>next</p></body></html>";
    let document = convert(html, "https://example.com/");
    assert_eq!(document.title, "My Page");
    assert_eq!(
        document.markdown,
        "# Title\n\nSome **bold** and _soft_ text with `x = 1`.\n\nSecond line\nnext"
    );
}

#[test]
fn drops_scripts_navigation_and_footers() {
    let html = "<body><nav><a href='/'>Home</a></nav><header>Site name</header>\
        <div class='sidebar'>Ads here</div><script>alert(1)</script>\
        <p>Body text</p><div aria-hidden='true'>hidden</div><footer>© 2026</footer></body>";
    assert_eq!(markdown(html), "Body text");
}

#[test]
fn resolves_links_and_drops_empty_ones() {
    let html = "<p>See <a href='setup.html'>the setup</a>, <a href='#top'>top</a>, \
        <a href='https://rust-lang.org'><img src='logo.png'></a> and \
        <a href='javascript:void(0)'>menu</a>.</p>";
    assert_eq!(
        markdown(html),
        "See [the setup](https://example.com/docs/setup.html), top, and menu."
    );
}

#[test]
fn writes_nested_and_numbered_lists() {
    let html = "<ul><li>One<ul><li>Inner</li></ul></li><li><p>Two</p></li></ul>\
        <ol start='3'><li>Three</li><li>Four</li></ol>";
    assert_eq!(
        markdown(html),
        "- One\n  - Inner\n- Two\n\n3. Three\n4. Four"
    );
}

#[test]
fn fences_code_blocks_with_their_language() {
    let html = "<p>Run:</p><pre><code class=\"language-rust\">fn main() {\n    println!(\"&lt;hi&gt;\");\n}\n</code></pre>";
    assert_eq!(
        markdown(html),
        "Run:\n\n```rust\nfn main() {\n    println!(\"<hi>\");\n}\n```"
    );
}

#[test]
fn turns_tables_into_markdown_tables() {
    let html = "<table><tr><th>Name</th><th>Size</th></tr>\
        <tr><td>a|b</td><td>1 <b>KB</b></td></tr><tr><td>c</td></tr></table>";
    assert_eq!(
        markdown(html),
        "| Name | Size |\n| --- | --- |\n| a\\|b | 1 **KB** |\n| c |  |"
    );
}

#[test]
fn quotes_blockquotes() {
    assert_eq!(
        markdown("<blockquote><p>One</p><p>Two</p></blockquote><p>After</p>"),
        "> One\n>\n> Two\n\nAfter"
    );
}

#[test]
fn prefers_the_main_content() {
    let filler = "word ".repeat(60);
    let html = format!(
        "<body><div>Menu stuff</div><main><h1>Article</h1><p>{filler}</p></main>\
         <div>Related links</div></body>"
    );
    let text = markdown(&html);
    assert!(text.starts_with("# Article"), "{text}");
    assert!(!text.contains("Menu stuff") && !text.contains("Related"));
}

#[test]
fn survives_broken_markup() {
    let text = markdown("<p>Open <b>bold <i>both</p><td>stray<li>item</ul></div><a href='x'>end");
    assert!(text.contains("Open **bold _both"), "{text}");
    assert!(text.contains("[end](https://example.com/docs/x)"), "{text}");
}

#[test]
fn keeps_formulas_from_their_alternative_text() {
    let html = "<p>Score <span class='mw-editsection'>[edit]</span><math alttext='{k_{1}}'><mi>k</mi></math> \
        <img alt='{k_{1}}' src='k.svg'> here.</p>";
    assert_eq!(markdown(html), "Score ${k_{1}}$ here.");
}
