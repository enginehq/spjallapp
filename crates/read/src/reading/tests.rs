use std::io::{Cursor, Write};
use std::sync::mpsc;

use super::*;
use crate::{Cell, Drawn, Item, Side, Style, Wanted, Words};

fn packed(files: &[(&str, &str)]) -> Arc<[u8]> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner().into()
}

fn blocks(name: &str, bytes: &Arc<[u8]>) -> Vec<Block> {
    match read(name, bytes) {
        Some(Document::Text(blocks)) => blocks,
        _ => panic!("{name} is no text"),
    }
}

/// What it says, one line for each block, with what it is.
fn said(blocks: &[Block]) -> Vec<String> {
    let one = |block: &Block| match block {
        Block::Heading(level, words, _) => format!("{level}# {}", words.plain()),
        Block::Words { words, depth, mark, .. } => {
            let mark = mark.as_deref().map(|mark| format!("{depth}{mark} ")).unwrap_or_default();
            format!("{mark}{}", words.plain())
        }
        Block::Typed(words) => format!("`{words}`"),
        Block::Table(rows) => {
            let cell = |cell: &Cell| format!("{}×{}", said(&cell.blocks).join("/"), cell.across);
            let row = |row: &Vec<Cell>| row.iter().map(cell).collect::<Vec<_>>().join("|");
            rows.iter().map(row).collect::<Vec<_>>().join(";")
        }
        Block::Picture(bytes, _) => format!("picture of {}", bytes.len()),
        Block::Line => "—".into(),
    };
    blocks.iter().map(one).collect()
}

const LINKS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn letter() -> Arc<[u8]> {
    let document = format!(
        r#"<w:document xmlns:w="w" xmlns:r="{LINKS}" xmlns:a="a" xmlns:wp="wp"><w:body>
        <w:p><w:pPr><w:pStyle w:val="Top"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Some </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>
          <w:r><w:rPr><w:b w:val="0"/><w:sz w:val="40"/></w:rPr><w:t>large</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="7"/></w:numPr></w:pPr><w:r><w:t>inner</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p>
        <w:p><w:hyperlink r:id="r1"><w:r><w:t>there</w:t></w:r></w:hyperlink>
          <w:del><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>
        <w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><a:blip r:embed="r2"/></wp:inline></w:drawing></w:r></w:p>
        <w:p><w:r><w:drawing><wp:inline><a:blip r:link="r3" r:embed="r3"/></wp:inline></w:drawing></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>both</w:t></w:r></w:p></w:tc></w:tr>
          <w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#
    );
    let styles = r#"<w:styles xmlns:w="w"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
        <w:style w:styleId="Top"><w:name w:val="My own"/><w:basedOn w:val="H1"/></w:style>
        <w:style w:styleId="H1"><w:name w:val="heading 1"/></w:style></w:styles>"#;
    let numbers = r#"<w:numbering xmlns:w="w"><w:abstractNum w:abstractNumId="3">
        <w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl>
        </w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="3"/></w:num></w:numbering>"#;
    let others = format!(
        r#"<Relationships><Relationship Id="r1" Type="{LINKS}/hyperlink" Target="https://example.org/" TargetMode="External"/>
        <Relationship Id="r2" Type="{LINKS}/image" Target="media/a.png"/>
        <Relationship Id="r3" Type="{LINKS}/image" Target="http://example.org/seen.png" TargetMode="External"/></Relationships>"#
    );
    packed(&[
        ("word/document.xml", &document),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbers),
        ("word/_rels/document.xml.rels", &others),
        ("word/media/a.png", "a picture"),
    ])
}

#[test]
fn a_letter_from_word() {
    let blocks = blocks("a.docx", &letter());
    assert_eq!(
        said(&blocks),
        [
            "1# Title",
            "Some boldlarge",
            "14. one",
            "24.a) inner",
            "15. two",
            "there",
            "picture of 9",
            "",
            "both×2;a×1|b×1",
        ]
    );
    let Block::Words { words, .. } = &blocks[1] else { panic!() };
    let looks: Vec<_> = words.0.iter().map(|(_, style)| (style.bold, style.size)).collect();
    assert_eq!(looks, [(false, Some(11.0)), (true, Some(11.0)), (false, Some(20.0))]);
    let Block::Words { words, .. } = &blocks[5] else { panic!() };
    assert_eq!(words.0[0].1.link.as_deref(), Some("https://example.org/"));
    let Block::Picture(_, size) = &blocks[6] else { panic!() };
    assert_eq!(*size, Some([100.0, 50.0]));
}

fn talk() -> Arc<[u8]> {
    let spaces = format!(r#"xmlns:p="p" xmlns:a="a" xmlns:r="{LINKS}""#);
    let link = |kind: &str, id: &str, to: &str| {
        format!(r#"<Relationship Id="{id}" Type="{LINKS}/{kind}" Target="{to}"/>"#)
    };
    let links = |all: String| format!("<Relationships>{all}</Relationships>");
    let holder = |kind: &str, place: &str, body: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="{kind}"/></p:nvPr></p:nvSpPr>
            <p:spPr>{place}</p:spPr><p:txBody>{body}</p:txBody></p:sp>"#
        )
    };
    // The slide is 1000 by 500 points.
    let place =
        r#"<a:xfrm><a:off x="1270000" y="635000"/><a:ext cx="6350000" cy="1270000"/></a:xfrm>"#;
    let master = format!(
        r#"<p:sldMaster {spaces}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></p:bgPr></p:bg>
        <p:spTree>{}</p:spTree></p:cSld><p:clrMap bg1="dk1" tx1="lt1"/>
        <p:txStyles><p:titleStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="4400"/></a:lvl1pPr></p:titleStyle></p:txStyles></p:sldMaster>"#,
        holder("title", place, r#"<a:bodyPr anchor="b"/>"#)
    );
    let theme = r#"<a:theme xmlns:a="a"><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="102030"/></a:dk1>
        <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1></a:clrScheme></a:themeElements></a:theme>"#;
    let first = format!(
        r#"<p:sld {spaces}><p:cSld><p:spTree>{}<p:grpSp><p:grpSpPr><a:xfrm><a:off x="0" y="0"/>
        <a:ext cx="1270000" cy="1270000"/><a:chOff x="0" y="0"/><a:chExt cx="100" cy="100"/></a:xfrm></p:grpSpPr>
        <p:sp><p:spPr><a:xfrm><a:off x="50" y="0"/><a:ext cx="50" cy="100"/></a:xfrm><a:solidFill><a:srgbClr val="FF0000">
        <a:lumMod val="50000"/></a:srgbClr></a:solidFill></p:spPr></p:sp></p:grpSp></p:spTree></p:cSld></p:sld>"#,
        holder("title", "", "<a:p><a:r><a:rPr b=\"1\"/><a:t>Hello</a:t></a:r></a:p>")
    );
    let second = format!(r#"<p:sld {spaces}><p:cSld><p:spTree/></p:cSld></p:sld>"#);
    let layout = format!(r#"<p:sldLayout {spaces}><p:cSld><p:spTree/></p:cSld></p:sldLayout>"#);
    let whole = format!(
        r#"<p:presentation {spaces}><p:sldIdLst><p:sldId id="256" r:id="b"/><p:sldId id="257" r:id="a"/></p:sldIdLst>
        <p:sldSz cx="12700000" cy="6350000"/></p:presentation>"#
    );
    packed(&[
        ("ppt/presentation.xml", &whole),
        (
            "ppt/_rels/presentation.xml.rels",
            &links(
                link("slide", "a", "slides/slide2.xml") + &link("slide", "b", "slides/slide1.xml"),
            ),
        ),
        ("ppt/slides/slide1.xml", &first),
        ("ppt/slides/slide2.xml", &second),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            &links(link("slideLayout", "l", "../slideLayouts/one.xml")),
        ),
        ("ppt/slideLayouts/one.xml", &layout),
        (
            "ppt/slideLayouts/_rels/one.xml.rels",
            &links(link("slideMaster", "m", "../slideMasters/one.xml")),
        ),
        ("ppt/slideMasters/one.xml", &master),
        ("ppt/slideMasters/_rels/one.xml.rels", &links(link("theme", "t", "/ppt/theme/one.xml"))),
        ("ppt/theme/one.xml", theme),
    ])
}

#[test]
fn slides_stand_as_their_master_says() {
    let Some(Document::Slides(slides)) = read("a.pptx", &talk()) else { panic!() };
    assert_eq!(slides.len(), 2);
    let slide = &slides[0];
    assert_eq!((slide.shape, slide.high, slide.back), (2.0, 500.0, Some([0x10, 0x20, 0x30])));
    let [title, red]: &[Item; 2] = slide.items.as_slice().try_into().unwrap();
    assert_eq!((title.place, title.down), (Some([0.1, 0.1, 0.5, 0.2]), Side::End));
    let Block::Words { words, side, .. } = &title.blocks[0] else { panic!() };
    assert_eq!(*side, Side::Middle);
    let style = Style { bold: true, size: Some(44.0), color: Some([255; 3]), ..Style::default() };
    assert_eq!(words.0, [("Hello".to_string(), style)]);
    // What is in a group is measured in the group's own way.
    assert_eq!((red.place, red.fill), (Some([0.05, 0.0, 0.05, 0.2]), Some([128, 0, 0])));
}

#[test]
fn a_page_is_only_its_words() {
    let page = r#"<!doctype html><title>no</title><style>p{}</style><script>alert(1)</script>
        <h2>Head   ing</h2><p>Some <b>bold</b>
        and <a href="https://example.org/x">there</a> and <a href="javascript:alert(1)">not</a></p>
        <ul><li>one<li>two<ol start=3><li>in</ol></ul><p hidden>hidden</p><p style="display: none">too</p>
        <img src="http://example.org/seen.png" alt="A cat"><img src="data:image/png;base64,YWJj">
        <img width=1 height=1 src="data:image/png;base64,YWJj"><iframe src="http://example.org"></iframe>
        <pre>  a
   b</pre><table><tr><th>x<td colspan=2>y<tr><td>1<td>2<td>3</table>"#;
    let blocks = blocks("a.html", &page.as_bytes().into());
    assert_eq!(
        said(&blocks),
        [
            "2# Head ing",
            "Some bold and there and not",
            "1• one",
            "1• two",
            "23. in",
            "[A cat]",
            "picture of 3",
            "`  a\n   b`",
            "x×1|y×2;1×1|2×1|3×1",
        ]
    );
    let Block::Words { words, .. } = &blocks[1] else { panic!() };
    let links: Vec<_> = words.0.iter().filter_map(|(_, style)| style.link.as_deref()).collect();
    assert_eq!(links, ["https://example.org/x"]);
}

const RICH: &str = concat!(
    r"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}{\f1 Courier New;}}{\colortbl;\red200\green0\blue1;}",
    r"{\*\secret not for us}\pard\qc\fs40 T\'edtle\par\pard Plain {\b bold} {\cf1 red} \f1 even\f0\par ",
    r#"\u9731?{\field{\*\fldinst HYPERLINK "https://example.org/"}{\fldrslt there}}.\par"#,
    r"{\pict\pngblip 616263}",
    r"\trowd\pard\intbl a\cell b\cell\row\trowd\pard\intbl c\cell\cell\row\pard end\par}"
);

#[test]
fn rich_text() {
    let blocks = blocks("a.rtf", &RICH.as_bytes().into());
    assert_eq!(
        said(&blocks),
        ["Títle", "Plain bold red even", "☃there.", "picture of 3", "a×1|b×1;c×1|×1", "end"]
    );
    let Block::Words { words, side, .. } = &blocks[0] else { panic!() };
    assert_eq!((words.0[0].1.size, *side), (Some(20.0), Side::Middle));
    let Block::Words { words, .. } = &blocks[1] else { panic!() };
    let looks = |words: &Words, at: usize| words.0[at].1.clone();
    assert!(looks(words, 1).bold && !looks(words, 2).bold);
    assert_eq!(looks(words, 3).color, Some([200, 0, 1]));
    assert!(words.0.last().unwrap().1.even);
    let Block::Words { words, .. } = &blocks[2] else { panic!() };
    assert_eq!(looks(words, 1).link.as_deref(), Some("https://example.org/"));
    assert_eq!(looks(words, 2).link, None);
}

fn folder(files: &[(&str, Vec<u8>)]) -> Arc<[u8]> {
    let mut folder = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    for (name, bytes) in files {
        folder.create_stream(name).unwrap().write_all(bytes).unwrap();
    }
    folder.into_inner().into_inner().into()
}

fn old_letter() -> Arc<[u8]> {
    let words = "Hi þere\r\u{13} HYPERLINK \"x\" \u{14}link\u{15}\ra\u{7}b\u{7}\u{7}\r";
    let mut main = vec![0; 512];
    main[2..4].copy_from_slice(&0xC1u16.to_le_bytes());
    let units: Vec<u16> = words.encode_utf16().collect();
    main[0x4C..0x50].copy_from_slice(&(units.len() as u32).to_le_bytes());
    // One piece, in two bytes a letter, right after the head.
    let mut table = vec![2];
    table.extend(16u32.to_le_bytes());
    table.extend(0u32.to_le_bytes());
    table.extend((units.len() as u32).to_le_bytes());
    table.extend([0, 0]);
    table.extend(512u32.to_le_bytes());
    table.extend([0, 0]);
    main[0x1A6..0x1AA].copy_from_slice(&(table.len() as u32).to_le_bytes());
    main.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    folder(&[("WordDocument", main), ("0Table", table)])
}

fn record(kind: u16, number: u16, holds: bool, inside: &[u8]) -> Vec<u8> {
    let first = number << 4 | if holds { 0xF } else { 0 };
    let mut all = [first.to_le_bytes(), kind.to_le_bytes()].concat();
    all.extend((inside.len() as u32).to_le_bytes());
    all.extend(inside);
    all
}

fn old_talk() -> Arc<[u8]> {
    let numbers = |all: &[u32]| all.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
    let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let anchor = [100i16, 576, 5184, 1000].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
    let title = record(3999, 0, false, &numbers(&[0]));
    let size = record(1001, 0, false, &numbers(&[5760, 4320]));
    let outline = [
        record(1011, 0, false, &numbers(&[2, 0, 0, 0, 0])),
        title.clone(),
        record(4008, 0, false, b"Old title"),
    ];
    let whole = record(1000, 0, true, &[size, record(4080, 0, true, &outline.concat())].concat());
    let named = record(0xF00D, 0, true, &record(3998, 0, false, &numbers(&[0])));
    let own = record(0xF00D, 0, true, &record(4000, 0, false, &wide("one\rtwo")));
    let shape = |words: &[u8]| {
        record(0xF004, 0, true, &[&*record(0xF010, 0, false, &anchor), words].concat())
    };
    let slide =
        record(1006, 0, true, &record(1036, 0, true, &[shape(&named), shape(&own)].concat()));
    let at = whole.len() as u32;
    let list = record(6002, 0, false, &numbers(&[2 << 20 | 1, 0, at]));
    let place = at + slide.len() as u32;
    let save = record(4085, 0, false, &numbers(&[0, 0, 0, place, 1]));
    let user = numbers(&[0, 0, 0, 0, place + list.len() as u32]);
    folder(&[("PowerPoint Document", [whole, slide, list, save].concat()), ("Current User", user)])
}

#[test]
fn files_of_long_ago() {
    // Without what says where rows end, all fields are in one.
    assert_eq!(said(&blocks("a.doc", &old_letter())), ["Hi þere", "link", "a×1|b×1|×1", ""]);
    let Some(Document::Slides(slides)) = read("a.ppt", &old_talk()) else { panic!() };
    let [title, own]: &[Item; 2] = slides[0].items.as_slice().try_into().unwrap();
    assert_eq!(said(&title.blocks), ["Old title"]);
    assert_eq!(said(&own.blocks), ["one", "two"]);
    assert_eq!(title.place.unwrap()[0], 0.1);
}

fn numbers(cells: &str) -> Arc<[u8]> {
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let book = format!(
        r#"<workbook xmlns="{main}" xmlns:r="{LINKS}"><sheets><sheet name="One" sheetId="1" r:id="a"/></sheets></workbook>"#
    );
    let others = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="a" Type="{LINKS}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
    );
    let sheet = format!(r#"<worksheet xmlns="{main}"><sheetData>{cells}</sheetData></worksheet>"#);
    let begin = others.replace("worksheets/sheet1.xml", "xl/workbook.xml");
    let begin = begin.replace("/worksheet\"", "/officeDocument\"");
    packed(&[
        ("_rels/.rels", &begin),
        ("xl/workbook.xml", &book),
        ("xl/_rels/workbook.xml.rels", &others),
        ("xl/worksheets/sheet1.xml", &sheet),
    ])
}

#[test]
fn sheets_and_rows() {
    let cells = r#"<row r="2"><c r="B2"><v>0.30000000000000004</v></c><c r="C2" t="inlineStr"><is><t>x</t></is></c></row>
        <row r="1048576"><c r="XFD1048576"><v>1</v></c></row>"#;
    let Some(Document::Sheets(sheets)) = read("a.xlsx", &numbers(cells)) else { panic!() };
    let rows: Vec<Vec<_>> =
        sheets[0].rows.iter().map(|row| row.iter().map(|field| &*field.words).collect()).collect();
    // The one that is far out is left out, not everything that is before it filled in.
    assert_eq!((&*sheets[0].name, rows), ("One", vec![vec![], vec!["", "0.3", "x"]]));
    let text = "a;b\r\n\"1;\n\"\"2\"\"\";3,5\n";
    let Some(Document::Sheets(sheets)) = read("a.csv", &text.as_bytes().into()) else { panic!() };
    let row = |at: usize| sheets[0].rows[at].iter().map(|field| (&*field.words, field.number));
    assert_eq!(row(1).collect::<Vec<_>>(), [("1;\n\"2\"", false), ("3,5", true)]);
}

/// Two pages, and a place on the first that leads somewhere.
fn paper() -> Arc<[u8]> {
    let page = "/Type /Page /Parent 2 0 R /MediaBox [0 0 200 100]";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        format!("<< {page} /Contents 5 0 R /Annots [6 0 R] >>"),
        format!("<< {page} /Rotate 90 >>"),
        "<< /Length 28 >>\nstream\n1 0 0 rg 0 50 100 50 re f   \nendstream".into(),
        "<< /Type /Annot /Subtype /Link /Rect [100 0 200 50] /A << /S /URI /URI (https://example.org/) >> >>".into(),
    ];
    let mut all = "%PDF-1.4\n".to_string();
    let mut places = Vec::new();
    for (n, object) in objects.iter().enumerate() {
        places.push(all.len());
        all.push_str(&format!("{} 0 obj\n{object}\nendobj\n", n + 1));
    }
    let table = all.len();
    all.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    places.iter().for_each(|place| all.push_str(&format!("{place:010} 00000 n \n")));
    all.push_str(&format!(
        "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF",
        objects.len() + 1
    ));
    all.into_bytes().into()
}

#[test]
fn pages_are_drawn_when_they_are_wanted() {
    let Some(Document::Pages(pages)) = read("a.pdf", &paper()) else { panic!() };
    assert_eq!(pages.sizes, [[200.0, 100.0], [100.0, 200.0]]);
    assert_eq!(pages.leads[0][0].place, [0.5, 0.5, 0.5, 0.5]);
    assert_eq!(&*pages.leads[0][0].to, "https://example.org/");
    let (tell, told) = mpsc::channel();
    let done = move |page, drawn: Option<Drawn>| drop(tell.send((page, drawn.unwrap())));
    (pages.ask)(Wanted { pages: vec![1, 0, 7], wide: 400, done: Box::new(done) });
    let (second, drawn) = told.recv().unwrap();
    assert_eq!((second, drawn.wide, drawn.high), (1, 400, 800));
    let (first, drawn) = told.recv().unwrap();
    assert_eq!((first, drawn.wide, drawn.high), (0, 400, 200));
    let dot = |x: usize, y: usize| &drawn.dots[(y * 400 + x) * 4..][..4];
    assert_eq!((dot(50, 50), dot(300, 150)), (&[255, 0, 0, 255][..], &[255; 4][..]));
    // One that asks for much too large a picture gets a smaller one.
    let (tell, told) = mpsc::channel();
    let done = move |_, drawn: Option<Drawn>| tell.send(drawn.unwrap().dots.len()).unwrap();
    (pages.ask)(Wanted { pages: vec![0], wide: 1_000_000, done: Box::new(done) });
    assert!(told.recv().unwrap() <= 100 << 20);
}

#[test]
fn what_is_made_to_do_harm_does_none() {
    // Much more than it seems.
    let much = " ".repeat(65 << 20);
    assert!(read("a.docx", &packed(&[("word/document.xml", &much)])).is_none());
    assert!(
        read("a.xlsx", &packed(&[("a", &much), ("b", &much), ("c", &much), ("d", &much)]))
            .is_none()
    );
    // Far inside itself.
    let deep = format!("{}deep{}", "<div>".repeat(5000), "<table><tr><td>".repeat(500));
    assert!(read("a.html", &deep.into_bytes().into()).is_none());
    let deep = format!(
        r#"<w:document xmlns:w="w"><w:body>{}<w:p/>{}</w:body></w:document>"#,
        "<w:tbl><w:tr><w:tc>".repeat(5000),
        "</w:tc></w:tr></w:tbl>".repeat(5000)
    );
    let _ = read("a.docx", &packed(&[("word/document.xml", &deep)]));
    let _ = read("a.rtf", &format!("{{\\rtf1{}x", "{".repeat(1 << 20)).into_bytes().into());
    // A style that is made from itself.
    let styles = r#"<w:styles xmlns:w="w"><w:style w:styleId="A"><w:basedOn w:val="A"/></w:style></w:styles>"#;
    let text = r#"<w:document xmlns:w="w"><w:body><w:p><w:pPr><w:pStyle w:val="A"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#;
    let letter = packed(&[("word/document.xml", text), ("word/styles.xml", styles)]);
    assert_eq!(said(&blocks("a.docx", &letter)), ["x"]);
    // Something else than its name says.
    for name in ["a.pdf", "a.docx", "a.xls", "a.ppt", "a.rtf"] {
        assert!(read(name, &b"<html><img src=http://example.org>"[..].into()).is_none(), "{name}");
    }
}

/// Files that were damaged, always in the same ways.
#[test]
fn damaged_files_end_well() {
    let all = [
        ("a.docx", letter()),
        ("a.pptx", talk()),
        ("a.xlsx", numbers(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#)),
        ("a.doc", old_letter()),
        ("a.ppt", old_talk()),
        ("a.rtf", RICH.as_bytes().into()),
        ("a.pdf", paper()),
    ];
    let mut chance = 7u32;
    let mut next = |most: usize| {
        chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (chance >> 8) as usize % most
    };
    for (name, bytes) in all {
        for _ in 0..150 {
            let mut bytes = bytes.to_vec();
            for _ in 0..1 + next(6) {
                let at = next(bytes.len());
                bytes[at] = [0, 0xFF, 0x7F, next(256) as u8][next(4)];
            }
            if next(4) == 0 {
                bytes.truncate(next(bytes.len()));
            }
            if let Some(Document::Pages(pages)) = read(name, &bytes.into()) {
                let (tell, told) = mpsc::channel();
                let done = move |_, _: Option<Drawn>| tell.send(()).unwrap_or_default();
                (pages.ask)(Wanted { pages: vec![0], wide: 100, done: Box::new(done) });
                let _ = told.recv_timeout(std::time::Duration::from_secs(5));
            }
        }
    }
}
