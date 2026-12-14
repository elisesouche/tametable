//! The full-text index (tantivy): one document per unit, section summary
//! and glossary entity, all analyzed for French (accents folded, stemmed).

use anyhow::Context;
use serde::Serialize;
use std::path::Path;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, QueryParser, TermQuery};
use tantivy::schema::{
    Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
    Value,
};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::{
    AsciiFoldingFilter, Language, LowerCaser, RemoveLongFilter, SimpleTokenizer, Stemmer,
    StopWordFilter, TextAnalyzer,
};
use tantivy::{Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

pub const TOKENIZER: &str = "fr";

type Scored = Vec<(f32, tantivy::DocAddress)>;

#[derive(Clone, Copy)]
pub struct Fields {
    pub doctype: Field,
    pub book: Field,
    pub kind: Field,
    pub loc: Field,
    pub ord: Field,
    pub title: Field,
    pub text: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let text_opts = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_stored();
    let f = Fields {
        doctype: b.add_text_field("doctype", STRING | STORED),
        book: b.add_text_field("book", STRING | STORED),
        kind: b.add_text_field("kind", STRING | STORED),
        loc: b.add_text_field("loc", STRING | STORED),
        ord: b.add_u64_field("ord", INDEXED | STORED),
        title: b.add_text_field("title", text_opts.clone()),
        text: b.add_text_field("text", text_opts),
    };
    (b.build(), f)
}

pub fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(40))
        .filter(LowerCaser)
        // before folding: the list is accented (é, où…)
        .filter(StopWordFilter::new(Language::French).expect("French stop words"))
        .filter(AsciiFoldingFilter)
        .filter(Stemmer::new(Language::French))
        .build()
}

pub struct Idx {
    pub index: Index,
    pub reader: IndexReader,
    pub f: Fields,
}

impl Idx {
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        let index = Index::open_in_dir(dir).context("opening the library index")?;
        Self::wrap(index)
    }

    pub fn open_or_create(dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let index = match Index::open_in_dir(dir) {
            Ok(i) => i,
            Err(_) => Index::create_in_dir(dir, schema().0).context("creating the index")?,
        };
        Self::wrap(index)
    }

    fn wrap(index: Index) -> anyhow::Result<Self> {
        index.tokenizers().register(TOKENIZER, analyzer());
        let (_, f) = schema();
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;
        Ok(Idx { index, reader, f })
    }

    pub fn writer(&self) -> anyhow::Result<IndexWriter> {
        self.index
            .writer(64_000_000)
            .context("locking the index for writing (is another `library index` running?)")
    }
}

/// A document to index.
pub struct Doc<'a> {
    pub doctype: &'a str,
    pub book: &'a str,
    pub kind: &'a str,
    pub loc: &'a str,
    pub ord: u64,
    pub title: &'a str,
    pub text: &'a str,
}

pub fn add(w: &IndexWriter, f: &Fields, d: &Doc) -> anyhow::Result<()> {
    let mut doc = TantivyDocument::new();
    doc.add_text(f.doctype, d.doctype);
    doc.add_text(f.book, d.book);
    doc.add_text(f.kind, d.kind);
    doc.add_text(f.loc, d.loc);
    doc.add_u64(f.ord, d.ord);
    doc.add_text(f.title, d.title);
    doc.add_text(f.text, d.text);
    w.add_document(doc)?;
    Ok(())
}

pub fn delete_book(w: &IndexWriter, f: &Fields, book: &str) {
    w.delete_term(Term::from_field_text(f.book, book));
}

#[derive(Debug, Clone, Default)]
pub struct Filters<'a> {
    pub book: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub doctype: Option<&'a str>,
}

/// A raw hit, before the library adds titles and citations.
#[derive(Debug, Clone, Serialize)]
pub struct RawHit {
    pub doctype: String,
    pub book: String,
    pub kind: String,
    pub loc: String,
    pub ord: u64,
    pub title: String,
    pub snippet: String,
    /// UTF-16 offsets into `snippet` (what JavaScript strings index by).
    pub highlights: Vec<[usize; 2]>,
    pub score: f32,
}

pub fn search(idx: &Idx, q: &str, filters: &Filters, limit: usize) -> anyhow::Result<Vec<RawHit>> {
    let searcher = idx.reader.searcher();
    let f = &idx.f;
    let mut parser = QueryParser::for_index(&idx.index, vec![f.title, f.text]);
    parser.set_field_boost(f.title, 2.0);
    let run = |conj: bool| -> anyhow::Result<(Box<dyn Query>, Scored)> {
        let mut p = parser.clone();
        if conj {
            p.set_conjunction_by_default();
        }
        let (text_q, _errors) = p.parse_query_lenient(q);
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, text_q)];
        for (field, val) in [
            (f.book, filters.book),
            (f.kind, filters.kind),
            (f.doctype, filters.doctype),
        ] {
            if let Some(v) = val.filter(|v| !v.is_empty()) {
                clauses.push((
                    Occur::Must,
                    Box::new(TermQuery::new(
                        Term::from_field_text(field, v),
                        IndexRecordOption::Basic,
                    )),
                ));
            }
        }
        let query: Box<dyn Query> = Box::new(BooleanQuery::new(clauses));
        let top = searcher.search(&*query, &TopDocs::with_limit(limit).order_by_score())?;
        Ok((query, top))
    };
    let (mut query, mut top) = run(true)?;
    if top.is_empty() {
        (query, top) = run(false)?;
    }
    let mut snippets = SnippetGenerator::create(&searcher, &*query, f.text)?;
    snippets.set_max_num_chars(220);
    let mut out = Vec::with_capacity(top.len());
    for (score, addr) in top {
        let doc: TantivyDocument = searcher.doc(addr)?;
        let s = |field: Field| {
            doc.get_first(field)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let text = s(f.text);
        let snip = snippets.snippet(&text);
        let (snippet, highlights) = if snip.fragment().is_empty() {
            (head(&text, 200), vec![])
        } else {
            let frag = snip.fragment().to_string();
            let hl = snip
                .highlighted()
                .iter()
                .map(|r| [utf16_len(&frag[..r.start]), utf16_len(&frag[..r.end])])
                .collect();
            (frag, hl)
        };
        out.push(RawHit {
            doctype: s(f.doctype),
            book: s(f.book),
            kind: s(f.kind),
            loc: s(f.loc),
            ord: doc.get_first(f.ord).and_then(|v| v.as_u64()).unwrap_or(0),
            title: s(f.title),
            snippet: snippet.replace('\n', " "),
            highlights,
            score,
        });
    }
    Ok(out)
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The first `n` characters, cut at a word boundary.
pub fn head(text: &str, n: usize) -> String {
    let t: String = text.chars().take(n).collect();
    if t.len() < text.len()
        && let Some(i) = t.rfind(char::is_whitespace)
    {
        return format!("{}…", &t[..i]);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use tantivy::tokenizer::TokenStream;

    fn tokens(s: &str) -> Vec<String> {
        let mut a = analyzer();
        let mut ts = a.token_stream(s);
        let mut v = vec![];
        while ts.advance() {
            v.push(ts.token().text.clone());
        }
        v
    }

    #[test]
    fn french_analyzer_folds_and_stems() {
        assert_eq!(tokens("élément"), tokens("elements"));
        assert_eq!(tokens("sorts"), tokens("sort"));
        assert_eq!(tokens("Sapience"), tokens("sapiences"));
        // Elision: l’Arcane gives a token for arcane.
        assert!(tokens("l’Arcane").contains(&tokens("arcane")[0]));
        // Stop words are not indexed, so they neither score nor highlight.
        assert!(tokens("de la des").is_empty());
        assert_eq!(tokens("pesée de Maât").len(), 2);
    }
}
