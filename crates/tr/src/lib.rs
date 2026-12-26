//! `tr!`: `format!` in the current language. The Italian and English texts are written where they are
//! used; the other languages come from `crates/core/lang/*.json`, keyed by the English text. A text
//! missing there, or with other placeholders, does not compile.

use std::collections::HashMap;
use std::sync::OnceLock;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{LitStr, Token};

const DICTIONARIES: [(&str, &str); 4] = [
    ("Es", include_str!("../../core/lang/es.json")),
    ("Fr", include_str!("../../core/lang/fr.json")),
    ("De", include_str!("../../core/lang/de.json")),
    ("Nl", include_str!("../../core/lang/nl.json")),
];

fn dictionaries() -> &'static Vec<(&'static str, HashMap<String, String>)> {
    static PARSED: OnceLock<Vec<(&str, HashMap<String, String>)>> = OnceLock::new();
    PARSED.get_or_init(|| DICTIONARIES.iter().map(|(l, json)| (*l, serde_json::from_str(json).expect("crates/core/lang: a JSON object of texts"))).collect())
}

struct Texts {
    it: LitStr,
    en: LitStr,
    /// The arguments of `format!`, with the comma before them.
    args: proc_macro2::TokenStream,
}

impl Parse for Texts {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let it = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok(Texts { it, en: input.parse()?, args: input.parse()? })
    }
}

/// `tr!("{n} righe", "{n} rows")`, with the arguments of `format!` after the two texts.
#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    let Texts { it, en, args } = syn::parse_macro_input!(input as Texts);
    let mut arms = vec![];
    for (lang, texts) in dictionaries() {
        let Some(text) = texts.get(&en.value()) else {
            let message = format!("no {lang} translation of this text in crates/core/lang/{}.json", lang.to_lowercase());
            return syn::Error::new(en.span(), message).to_compile_error().into();
        };
        // The span of the written text: `{name}` then finds the variables of the caller.
        let (lang, text) = (format_ident!("{lang}"), LitStr::new(text, en.span()));
        arms.push(quote!(::open_schema_core::lang::Lang::#lang => ::std::format!(#text #args),));
    }
    quote! {
        match ::open_schema_core::lang::current() {
            ::open_schema_core::lang::Lang::En => ::std::format!(#en #args),
            ::open_schema_core::lang::Lang::It => ::std::format!(#it #args),
            #(#arms)*
        }
    }
    .into()
}
